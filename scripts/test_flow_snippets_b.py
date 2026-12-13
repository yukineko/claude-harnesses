"""Claim-reproduction tests for crates/flow (skill-only plugin), part B.

Every test pins what is OBSERVED today about a prose claim in
crates/flow/skills/flow/SKILL.md. Commands are extracted from the SKILL text
(fenced blocks / inline code) so a prose change breaks the test. The SKILL path
can be redirected with FLOW_SKILL_MD (used for RED checks).

Real binaries (backlog, compass, hypothesis, overwatch, specforge) are built
once from this checkout and run with a temp HOME, temp git repos and, where the
store boundary matters, a linked worktree. The real ~/.claude, ~/.backlog and
$HOME are never touched.

Run: python3 -m pytest -q scripts/test_flow_snippets_b.py
"""
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATE = ROOT / "crates" / "flow"
SKILL = Path(os.environ.get("FLOW_SKILL_MD", ROOT / "crates" / "fde" / "skills" / "loop" / "SKILL.md"))  # loop moved flow -> /fde:loop (stage-3 p14)
TAXONOMY = ROOT / "docs" / "backlog-tag-taxonomy.md"

CHARTER_JSON = json.dumps({
    "north_star": "ship it",
    "definition_of_done": ["tests pass"],
    "measuring_stick": "tests passing",
    "current_gap": "gap",
    "next_action": "act",
    "parked": [],
})

_BUILT = False


def target_dir():
    return Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"


def bin_path(name):
    global _BUILT
    if not _BUILT:
        cargo = shutil.which("cargo") or str(Path.home() / ".cargo" / "bin" / "cargo")
        r = subprocess.run(
            [cargo, "build", "-q", "-p", "backlog", "-p", "compass", "-p", "hypothesis",
             "-p", "overwatch", "-p", "specguard"],
            cwd=ROOT, capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
        _BUILT = True
    p = target_dir() / name
    assert p.exists(), p
    return p


def skill_text():
    # citation markers ` [test: ...]` are bookkeeping, not prose
    return re.sub(r" ?\[test: [^\]]+\]", "", SKILL.read_text(encoding="utf-8"))


def skill_cmd(prefix, subs=None):
    """Extract the command line starting with `prefix` from SKILL.md (fenced
    block or inline code), joining `\\` continuations and dropping a trailing
    `  # comment`. Returns the shlex-split argv with `subs` (token -> value)
    applied. Raises AssertionError when the SKILL has no such command."""
    lines = skill_text().splitlines()
    # fenced/standalone lines win over inline-code mentions in prose
    hits = [(i, raw.strip()) for i, raw in enumerate(lines) if raw.strip().startswith(prefix)]
    for i, raw in enumerate(lines):
        im = re.search(r"`(" + re.escape(prefix) + r"[^`]*)`", raw)
        if im and not raw.strip().startswith(prefix):
            hits.append((i, im.group(1)))
    for i, m in hits:
        j = i
        while m.endswith("\\"):
            j += 1
            m = m[:-1] + " " + lines[j].strip()
        m = re.sub(r"\s{2,}#.*$", "", m)
        for k, v in (subs or {}).items():
            m = m.replace(k, v)
        return shlex.split(m)
    raise AssertionError(f"SKILL.md has no command starting {prefix!r}")


def skill_has(phrase):
    assert phrase in skill_text(), f"SKILL.md no longer contains {phrase!r}"


def flag_value(argv, flag, value):
    argv = list(argv)
    i = argv.index(flag)
    argv[i + 1] = value
    return argv


class Sandbox:
    """Temp base dir with a HOME, a shim dir (fake condukt answering
    'not claimed') and helpers to run the real binaries."""

    def __init__(self, tc):
        self.tmp = tempfile.TemporaryDirectory(prefix="flowb.")
        tc.addCleanup(self.tmp.cleanup)
        self.base = Path(os.path.realpath(self.tmp.name))
        self.home = self.base / "home"
        self.shim = self.base / "shim"
        self.extra_bin = self.base / "extrabin"
        for d in (self.home, self.shim, self.extra_bin):
            d.mkdir()
        c = self.shim / "condukt"
        c.write_text("#!/bin/sh\necho '{\"claimed\":false}'\nexit 1\n")
        c.chmod(c.stat().st_mode | stat.S_IXUSR)

    def env(self, **extra):
        e = {
            "HOME": str(self.home),
            "PATH": f"{self.extra_bin}:{self.shim}:/usr/bin:/bin:/usr/sbin:/sbin",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_SYSTEM": "/dev/null",
            "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t",
            "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t",
        }
        e.update(extra)
        return e

    def run(self, argv, cwd, stdin=None, **extra_env):
        argv = list(argv)
        exe = argv[0]
        if exe in ("backlog", "compass", "hypothesis", "overwatch", "specforge"):
            argv[0] = str(bin_path(exe))
        return subprocess.run(argv, cwd=cwd, env=self.env(**extra_env), input=stdin,
                              capture_output=True, text=True)

    def git(self, cwd, *args):
        r = subprocess.run(["git", *args], cwd=cwd, env=self.env(),
                           capture_output=True, text=True)
        assert r.returncode == 0, f"git {args}: {r.stderr}"
        return r.stdout

    def init_repo(self, name="primary", files=None):
        p = self.base / name
        p.mkdir()
        self.git(p, "init", "-q", "-b", "main")
        (p / "README").write_text("x\n")
        for rel, body in (files or {}).items():
            f = p / rel
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(body)
        self.git(p, "add", "-A")
        self.git(p, "commit", "-q", "-m", "init")
        return p

    def worktree(self, primary, name):
        w = self.base / name
        self.git(primary, "worktree", "add", "-q", "-b", name, str(w))
        return w


FAIL_SH = "#!/bin/sh\necho boom >&2\nexit 1\n"


def backlog_fixture(tc, titles=("T one", "T two"), tags=None):
    """Primary checkout with .backlog/tasks.toml committed (tasks filed by the
    real `backlog add` from a throwaway linked worktree, each reproduced by a
    failing tracked script), plus a fresh linked worktree `w`.
    Returns (sandbox, primary, linked, ids)."""
    sb = Sandbox(tc)
    primary = sb.init_repo(files={"tests/fail.sh": FAIL_SH})
    os.chmod(primary / "tests" / "fail.sh", 0o755)
    seeder = sb.worktree(primary, "seeder")
    ids = []
    for i, t in enumerate(titles):
        args = ["backlog", "add", "--title", t, "--project", str(seeder),
                "--repro-test", "bash tests/fail.sh"]
        if i == 0:
            args += ["--priority", "p1"]
        for tag in (tags or {}).get(t, []):
            args += ["--tag", tag]
        r = sb.run(args, seeder)
        assert r.returncode == 0, r.stderr
        ids.append(re.search(r"added: (\w+)", r.stdout).group(1))
    (primary / ".backlog").mkdir()
    shutil.copy(seeder / ".backlog" / "tasks.toml", primary / ".backlog" / "tasks.toml")
    sb.git(primary, "add", "-A")
    sb.git(primary, "commit", "-q", "-m", "seed backlog")
    sb.git(primary, "worktree", "remove", "--force", str(seeder))
    linked = sb.worktree(primary, "w")
    return sb, primary, linked, ids


def compass_fixture(tc, charter=True):
    sb = Sandbox(tc)
    primary = sb.init_repo()
    if charter:
        scratch = sb.base / "scratch"
        scratch.mkdir()
        r = sb.run(["compass", "charter", "--write", CHARTER_JSON], scratch)
        assert r.returncode == 0, r.stderr
        (primary / ".compass").mkdir()
        shutil.copy(scratch / ".compass" / "charter.md", primary / ".compass" / "charter.md")
        sb.git(primary, "add", "-A")
        sb.git(primary, "commit", "-q", "-m", "charter")
    linked = sb.worktree(primary, "w")
    return sb, primary, linked


def tree_snapshot(root):
    snap = {}
    for p in sorted(Path(root).rglob("*")):
        if ".git" in p.relative_to(root).parts[:1]:
            continue
        if p.is_file():
            snap[str(p.relative_to(root))] = p.read_bytes()
    return snap


def first_json(text):
    obj, _ = json.JSONDecoder().raw_decode(text.lstrip())
    return obj








class TestGapRoute(unittest.TestCase):
    """Pins what `compass gap` and `compass route` ACTUALLY output. (The earlier
    prose told the reader to take `to_condukt` from `compass gap`; that defect,
    backlog acf4f7ba, is fixed and scripts/test_backlog_acf4f7ba.py now guards
    the prose against naming gap fields that gap does not output.)"""

    # progress_excerpt was removed by user ruling 2026-10-27 (progress.md is no
    # longer a gap input); it is pinned ABSENT below.
    # discovery_dedup added by user ruling 2026-11-21 (backlog fa5d751c).
    GAP_KEYS = {"dod", "recent_activity", "measuring_stick",
                "last_outcome", "opportunities", "discovery_dedup"}


    def test_claim_gap_route_route_emits_to_condukt_and_context(self):
        sb, primary, linked = compass_fixture(self)
        dec = {"goal": "g", "tasks": [
            {"id": "t1", "title": "small", "size": "s", "done_criteria": "d"},
            {"id": "t2", "title": "huge", "size": "xl"}]}
        r = sb.run(["compass", "route"], linked, stdin=json.dumps(dec))
        self.assertEqual(r.returncode, 0, r.stderr)
        routing = first_json(r.stdout)
        self.assertEqual([t["id"] for t in routing["to_condukt"]], ["t1"])
        self.assertEqual([t["id"] for t in routing["parked"]], ["t2"])
        self.assertIsNone(routing["edge"])
        # the handoff text after the JSON carries the 3 context fields the SKILL asks for
        self.assertIn("- north_star: ship it", r.stdout)
        self.assertIn("- current_gap: gap", r.stdout)
        self.assertIn("- measuring_stick: tests passing", r.stdout)
        # user ruling 2026-10-27: parked tasks are printed only and stored
        # nowhere — route no longer writes .claude/progress.md
        self.assertIn("huge", r.stdout)
        self.assertFalse((linked / ".claude" / "progress.md").exists())
        # route needs a decomposition JSON on stdin (or --file); without one it fails
        bad = sb.run(["compass", "route"], linked, stdin="")
        self.assertNotEqual(bad.returncode, 0)
        # and it is still refused from the primary checkout (the refusal was
        # kept unchanged when the progress.md write was removed)
        before = tree_snapshot(primary)
        pr = sb.run(["compass", "route"], primary, stdin=json.dumps(dec))
        self.assertNotEqual(pr.returncode, 0)
        self.assertEqual(tree_snapshot(primary), before)


class TestCarveSentinel(unittest.TestCase):
    def test_claim_carve_sentinel(self):
        sb, primary, linked = compass_fixture(self, charter=False)
        r = sb.run(["compass", "charter", "--write", CHARTER_JSON], linked)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((linked / ".compass" / "charter.md").is_file())
        self.assertFalse((primary / ".compass").exists())
        ev = sb.run(["compass", "evaluate"], linked)
        self.assertEqual(ev.returncode, 0, ev.stderr)
        j = json.loads(ev.stdout)
        self.assertEqual(set(j), {"open_questions", "status", "round"})
        self.assertEqual(j["status"], "open")
        self.assertTrue(j["open_questions"])
        # a human who walks away answers defer:true -> status becomes "sentinel"
        ans = {"gate": "C3", "reference": "definition_of_done[0]", "value": "x", "defer": True}
        ap = sb.run(["compass", "apply", "--answer", json.dumps(ans)], linked)
        self.assertEqual(ap.returncode, 0, ap.stderr)
        self.assertEqual(json.loads(ap.stdout)["status"], "sentinel")
        # re-anchored 2026-11-21 (tC): 「`sentinel` に落ちた場合は … ループを終えること（Step 4 へ）」
        # (a carve the human walked away from stops the loop) -> ruling 2026-11-21 (only the
        # circuit breaker stops /flow): a carve that cannot finish does not stop the loop — the
        # item is cancelled/left with the reason and the loop continues. So no SKILL line may tie
        # `sentinel` to a stop, unless it is the explicit negation (止めない / 止まらない).
        stop_words = ("停止", "止め", "ループを終え", "Step 4")
        bad = [l for l in skill_text().splitlines()
               if "sentinel" in l and any(w in l for w in stop_words)
               and not any(n in l for n in ("止めない", "止まらない"))]
        self.assertEqual(bad, [], "SKILL.md still stops the loop on a carve `sentinel`")

    def test_claim_carve_sentinel_no_defer_stays_open(self):
        sb, _primary, linked = compass_fixture(self, charter=False)
        sb.run(["compass", "charter", "--write", CHARTER_JSON], linked)
        sb.run(["compass", "evaluate"], linked)
        ans = {"gate": "C3", "reference": "definition_of_done[0]", "value": "x", "defer": False}
        ap = sb.run(["compass", "apply", "--answer", json.dumps(ans)], linked)
        self.assertEqual(ap.returncode, 0, ap.stderr)
        self.assertNotEqual(json.loads(ap.stdout)["status"], "sentinel")



class TestCompassFailDetectable(unittest.TestCase):
    def test_claim_compass_fail_detectable_no_charter(self):
        sb, _primary, linked = compass_fixture(self, charter=False)
        r = sb.run(["compass", "gap"], linked)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout.strip(), "", "failure must not emit a plausible empty move")
        self.assertIn("charter", r.stderr)

    def test_claim_compass_fail_detectable_unreadable_charter(self):
        sb, _primary, linked = compass_fixture(self, charter=False)
        (linked / ".compass").mkdir()
        (linked / ".compass" / "charter.md").write_bytes(b"\xff\xfe\x00bad")
        r = sb.run(["compass", "gap"], linked)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout.strip(), "")

    def test_claim_compass_fail_detectable_garbage_charter(self):
        """The claim is that a corrupt charter is a detectable failure. A UTF-8
        charter that parses to nothing (here: unclosed front matter) once exited
        0 with dod=[] and measuring_stick="" - an empty move that reads as
        'no gap' (backlog 50bceba2). This asserts the claimed behaviour."""
        sb, _primary, linked = compass_fixture(self, charter=False)
        (linked / ".compass").mkdir()
        (linked / ".compass" / "charter.md").write_text("---\nnorth_star: [unclosed\n---\n")
        r = sb.run(["compass", "gap"], linked)
        self.assertNotEqual(r.returncode, 0, f"exit 0 with stdout {r.stdout[:120]!r}")


class TestBacklogNextError(unittest.TestCase):
    def test_claim_backlog_next_error(self):
        sb, _primary, linked, _ = backlog_fixture(self)
        store = linked / ".backlog" / "tasks.toml"
        good = store.read_bytes()
        store.write_text("this is = = not toml [[\n")
        for extra in ([], ["--claim"]):
            r = sb.run(["backlog", "next", *extra], linked)
            self.assertNotEqual(r.returncode, 0, f"next {extra}: {r.stdout!r}")
            self.assertIn("failed to parse", r.stderr)
            self.assertNotIn("no pending tasks", r.stdout)
        # control: the same command on the intact store succeeds and hands out a task
        store.write_bytes(good)
        ok = sb.run(["backlog", "next"], linked)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertIn('"id"', ok.stdout)


def hyp_id(sb, cwd, text):
    r = sb.run(["hypothesis", "add", text], cwd)
    assert r.returncode == 0, r.stderr
    return r.stdout.strip().split()[0]


class TestRat(unittest.TestCase):

    def test_claim_rat_unknown_hypothesis_is_an_error_not_empty(self):
        sb = Sandbox(self)
        repo = sb.init_repo()
        r = sb.run(["hypothesis", "rat", "nonexist"], repo)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout.strip(), "")

    def test_claim_rat_tested_out_of_range_fails(self):
        sb = Sandbox(self)
        repo = sb.init_repo()
        hid = hyp_id(sb, repo, "h1")
        r = sb.run(["hypothesis", "tested", hid, "9"], repo)
        self.assertNotEqual(r.returncode, 0)




OVERWATCH_SESSION = "flowb-session"


def ow(sb, repo, argv, **kw):
    return sb.run(argv, repo, CLAUDE_CODE_SESSION_ID=OVERWATCH_SESSION, **kw)






class TestFailVsPending(unittest.TestCase):
    def picked(self, sb, cwd):
        r = sb.run(["backlog", "next", "--claim", "--project", str(cwd)], cwd)
        self.assertEqual(r.returncode, 0, r.stderr)
        try:
            return first_json(r.stdout)["id"]
        except Exception:
            return None

    def test_claim_fail_vs_pending_fail_withdraws_task(self):
        sb, _p, linked, (a, b) = backlog_fixture(self)
        fail = skill_cmd("backlog fail <id> --reason", {"<id>": a, '<概要>': "x"})
        self.assertEqual(fail[:2], ["backlog", "fail"])
        r = sb.run(["backlog", "fail", a, "--reason", "x"], linked)
        self.assertEqual(r.returncode, 0, r.stderr)
        pending = sb.run(["backlog", "list", "--status", "pending"], linked).stdout
        self.assertNotIn(a, pending)
        self.assertEqual(self.picked(sb, linked), b, "failed task must not be handed out")
        self.assertIsNone(self.picked(sb, linked), "and nothing else is left to hand out")


    def test_claim_fail_vs_pending_done_closes_only_that_id(self):
        sb, _p, linked, (a, b) = backlog_fixture(self)
        r = sb.run(["backlog", "done", b, "--duplicate-of", a], linked)
        self.assertEqual(r.returncode, 0, r.stderr)
        rows = {t["id"]: t["status"] for t in
                json.loads(sb.run(["backlog", "list", "--json"], linked).stdout)}
        self.assertEqual(rows, {a: "pending", b: "done"})


def forge_config(agent_output):
    script = f"cat >/dev/null; cat <<'FORGE_EOF'\n{agent_output}\nFORGE_EOF"
    return (
        '[project]\nname = "Demo"\nroot = "."\n\n[agent]\ncommand = "bash"\n'
        f"args = [\"-c\", {json.dumps(script)}]\n\n"
        '[output]\nspec_dir = "specs"\nsentinel = ".forge-pending"\n'
    )


TWO_REQ_DRAFT = """[[requirement]]
id = "R1"
statement = "first"
acceptance = ["a1", "a2"]
canon = ["docs/a.md#x"]
falsifiable = true
repro_test = "bash tests/fail.sh"

[[requirement]]
id = "R2"
statement = "second"
acceptance = ["b1"]
canon = ["docs/a.md#y"]
falsifiable = true
repro_test = "bash tests/fail.sh"

<<<SPEC_DRAFT>>>
rigor: pass
needs_user: no
summary: s"""


class TestSpecforge(unittest.TestCase):
    def setUp(self):
        self.sb = Sandbox(self)
        self.primary = self.sb.init_repo(files={"specforge.toml": forge_config(TWO_REQ_DRAFT),
                                                "tests/fail.sh": FAIL_SH,
                                                ".gitignore": ".scratch/\n"})
        self.w = self.sb.worktree(self.primary, "w")
        (self.sb.base / "req.md").write_text("req text\n")
        self.req = str(self.sb.base / "req.md")

    def draft_argv(self, sid, req=True):
        argv = skill_cmd("specforge draft --id", {"<spec id>": sid, "<課題タイトル>": "title"})
        argv = ["specforge", *argv[1:]]
        self.assertIn("--req", argv)
        self.assertIn("--id", argv)
        if req:
            argv = flag_value(argv, "--req", self.req)
        else:
            i = argv.index("--req")
            del argv[i:i + 2]
        return argv

    def ratify_argv(self, sid):
        argv = skill_cmd("specforge ratify --id", {"<spec id>": sid, "<なぜこの spec を受け入れるか>": "because"})
        self.assertIn("--reason", argv)
        return ["specforge", *argv[1:]]

    def status_of(self, sid):
        return re.search(r'(?m)^status = "(\w+)"', (self.w / "specs" / f"{sid}.toml").read_text()).group(1)

    def fake_backlog(self, log):
        """A `backlog` on PATH that logs argv: list -> [], add -> ok."""
        f = self.sb.extra_bin / "backlog"
        f.write_text(
            "#!/bin/sh\n"
            f"printf '%s\\n' \"$*\" >> {shlex.quote(str(log))}\n"
            'if [ "$1" = "list" ]; then echo "[]"; fi\n'
            "exit 0\n")
        f.chmod(f.stat().st_mode | stat.S_IXUSR)

    def test_claim_specforge_positional_arg_rejected(self):
        r = self.sb.run(["specforge", "draft", "a positional issue text", "--id", "p"], self.w)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("unexpected argument", r.stderr)
        self.assertFalse((self.w / "specs" / "p.toml").exists())

    def test_claim_specforge_draft_requires_id(self):
        r = self.sb.run(["specforge", "draft", "--req", self.req], self.w)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("--id", r.stderr)





    def spec_tasks(self, sid):
        listed = self.sb.run(["backlog", "list", "--json"], self.w)
        self.assertEqual(listed.returncode, 0, listed.stderr)
        tasks = json.loads(listed.stdout) if listed.stdout.strip() else []
        return [t for t in tasks if f"spec:{sid}" in t.get("tags", [])]













def _section(text, start_pat, level_prefix):
    """Body of the section whose heading line matches `start_pat`, up to the
    next heading of the same or higher level (`level_prefix` e.g. '#### ')."""
    lines = text.splitlines()
    for i, ln in enumerate(lines):
        if re.match(start_pat, ln):
            out = []
            depth = len(level_prefix.strip())
            for nxt in lines[i + 1:]:
                m = re.match(r"^(#+) ", nxt)
                if m and len(m.group(1)) <= depth:
                    break
                out.append(nxt)
            return "\n".join(out)
    raise AssertionError(f"SKILL.md has no section matching {start_pat!r}")


class TestBudgetCheck(unittest.TestCase):
    """The 3-1 budget pre-check: `budgetguard check`, exit 0 only = proceed."""

    _built = False

    @classmethod
    def budgetguard(cls):
        if not cls._built:
            cargo = shutil.which("cargo") or str(Path.home() / ".cargo" / "bin" / "cargo")
            r = subprocess.run([cargo, "build", "-q", "-p", "budgetguard"],
                               cwd=ROOT, capture_output=True, text=True)
            assert r.returncode == 0, r.stderr
            cls._built = True
        p = target_dir() / "budgetguard"
        assert p.exists(), p
        return p

    def _cmd(self):
        # re-anchored 2026-11-21 (tC): `budgetguard check` is the FIRST bash block of 3-1 and its
        # nonzero exit sends the loop to Step 4 -> ruling 2026-11-21 (budget over/undetermined is no
        # longer an early exit; budget is information / batch-width only) and 3-1 now opens with a
        # fenced `backlog sync`, so every 3-1 fence is searched. The exit-code tests below pin what
        # the width decision reads (exit 0 + pressure), not an exit path.
        sec = _section(skill_text(), r"^### 3-1\. ", "### ")  # /fde:loop uses ### (was #### in flow)
        blocks = re.findall(r"```bash\n(.*?)```", sec, re.S)
        self.assertTrue(blocks, "3-1 has no fenced bash block")
        lines = [re.sub(r"\s{2,}#.*$", "", l).strip() for b in blocks for l in b.splitlines()]
        cmds = [l for l in lines if l.startswith("budgetguard check")]
        self.assertEqual(len(cmds), 1, f"3-1 fences hold {len(cmds)} `budgetguard check` lines: {blocks!r}")
        return cmds[0]

    def _run(self, config=None, ledger=None, with_binary=True):
        sb = Sandbox(self)
        cwd = sb.base / "proj"
        cwd.mkdir()
        if config is not None:
            (cwd / "budgetguard.toml").write_text(config)
        if ledger is not None:
            d = sb.home / ".budgetguard" / "state"
            d.mkdir(parents=True)
            (d / "ledger.json").write_text(ledger)
        if with_binary:
            (sb.extra_bin / "budgetguard").symlink_to(self.budgetguard())
        env = sb.env()
        env.pop("BUDGETGUARD_DISABLE", None)
        return subprocess.run(["sh", "-c", self._cmd()], cwd=cwd, env=env,
                              capture_output=True, text=True)

    @staticmethod
    def _today_ledger(usd):
        today = subprocess.run(["date", "+%Y-%m-%d"], capture_output=True, text=True).stdout.strip()
        return json.dumps({"days": {today: {"sessions": {"s1": usd}}}})

    CFG = "[daily]\nwarn_usd = 5.0\nblock_usd = 10.0\n"

    def _verdict(self, r):
        try:
            return json.loads(r.stdout.strip())["verdict"]
        except Exception:
            return f"<no verdict; stdout={r.stdout!r} stderr={r.stderr!r}>"

    def test_claim_budget_frontmatter_allows_budgetguard(self):
        fm = skill_text().split("---")[1]
        line = next(l for l in fm.splitlines() if l.startswith("allowed-tools:"))
        self.assertIn("Bash(budgetguard:*)", line)

    def test_claim_budget_over_is_nonzero(self):
        r = self._run(self.CFG, self._today_ledger(10.0))
        self.assertEqual(self._verdict(r), "over", r)
        self.assertNotEqual(r.returncode, 0)

    def test_claim_budget_corrupt_ledger_is_nonzero(self):
        r = self._run(self.CFG, "{ not a ledger")
        self.assertEqual(self._verdict(r), "undetermined", r)
        self.assertNotEqual(r.returncode, 0)

    def test_claim_budget_corrupt_config_is_nonzero(self):
        r = self._run("[daily\nblock_usd = = 1\n", self._today_ledger(999.0))
        self.assertEqual(self._verdict(r), "undetermined", r)
        self.assertNotEqual(r.returncode, 0)

    def test_claim_budget_within_is_zero(self):
        r = self._run(self.CFG, self._today_ledger(1.0))
        self.assertEqual(self._verdict(r), "within", r)
        self.assertEqual(r.returncode, 0, r)

    def test_claim_budget_missing_binary_is_nonzero(self):
        # Not in PATH => the shell reports 127. re-anchored 2026-11-21 (tC): "exit 0 以外 -> Step 4"
        # -> budget is information / batch-width only: a missing binary is "not exit 0", i.e. the
        # budget is undetermined, so it must never read as "within, no pressure" (full batch width).
        r = self._run(self.CFG, self._today_ledger(1.0), with_binary=False)
        self.assertNotEqual(r.returncode, 0, r)


if __name__ == "__main__":
    unittest.main()
