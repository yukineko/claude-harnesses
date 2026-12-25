#!/usr/bin/env python3
"""Unit tests for the `--no-verify` bypass-closing arrangement.

Stdlib-only (`unittest`), same shape as `scripts/test_precommit_hook.py`: every
assertion is made against a THROWAWAY `git init` repository holding copies of
the hooks and stub scanners whose exit codes this test chooses.  Nothing here
runs a stub against the real repository, and nothing here writes to it.

    python3 scripts/test_gate_bypass.py

What is under test (one property each)

  .githooks/pre-commit        on green, certifies the tree it inspected into a
                              PER-WORKTREE sentinel, and clears the bypass
                              ledger
  .githooks/post-commit       compares the committed tree against that sentinel;
                              mismatch or absence appends to a REPO-WIDE ledger
  .githooks/pre-merge-commit  execs pre-commit, because a true merge commit runs
                              pre-merge-commit and NOT pre-commit
  .githooks/post-merge        execs post-commit for a real merge commit, because
                              post-commit does NOT run on a merge at all
  .githooks/pre-push          blocks while the ledger is non-empty, and blocks
                              when it cannot run the check at all
  scripts/gate-bypass.py      ledger consumer: 0 clean / 1 outstanding /
                              2 undetermined

Point the suite at a MUTATED copy to observe it going RED:

    GATE_HOOKS_UNDER_TEST=/tmp/mutant/.githooks \\
    GATE_SCRIPTS_UNDER_TEST=/tmp/mutant/scripts \\
    python3 scripts/test_gate_bypass.py

`KnownDefects` at the bottom is NOT a pass list.  Each test there pins behaviour
that was OBSERVED and is WRONG, so that the defect is recorded in executable
form instead of only in a report.  Every one of them must be inverted when the
corresponding defect is fixed; the docstrings say so individually.
"""

from __future__ import annotations

import json
import os
import shutil
import stat
import subprocess
import tempfile
import sys
import unittest
from pathlib import Path

_HERE = Path(__file__).resolve().parent
_REPO = _HERE.parent

_HOOKS_DIR = Path(
    os.environ.get("GATE_HOOKS_UNDER_TEST", _REPO / ".githooks")
).resolve()
_SCRIPTS_DIR = Path(
    os.environ.get("GATE_SCRIPTS_UNDER_TEST", _REPO / "scripts")
).resolve()

HOOKS = (
    "pre-commit",
    "post-commit",
    "pre-merge-commit",
    "post-merge",
    "pre-push",
    "commit-msg",
)

def _precommit_scanners():
    """The scanners .githooks/pre-commit invokes, in order, read from the
    `run <scanner> <label>` lines of the hook under test.

    Derived rather than hand-copied: this harness needs every scanner the hook
    asks for to EXIST as a stub (the hook correctly blocks on a missing one),
    and the hand-kept copy drifted (check-prose-tests.py and
    check-doc-duplication.py were added to the hook but not here, so every
    seed commit was blocked). Whether the hook still runs the RIGHT list is
    pinned separately by the frozen EXPECTED_SCANNERS in
    scripts/test_precommit_hook.py; this derivation does not replace that.

    An empty result would turn every `ran() == SCANNERS` assertion below into
    a comparison of two empty lists, so it raises instead of returning [].
    """
    hook = _HOOKS_DIR / "pre-commit"
    found = [
        line.split()[1]
        for line in hook.read_text().splitlines()
        if line.startswith("run ") and len(line.split()) >= 2
    ]
    if not found:
        raise RuntimeError("no `run <scanner>` lines found in %s" % hook)
    return found


SCANNERS = _precommit_scanners() + [
    # check-test-weakening.py runs last: it fires from .githooks/commit-msg,
    # which git invokes only after pre-commit (and every scanner above) has
    # already succeeded — see commit-msg's own header for why it moved there.
    "check-test-weakening.py",
]

# What .githooks/post-merge runs after a TRUE (two-parent) merge, whatever
# pre-merge-commit did: its version-collision report calls
# check-version-bumped.py once against ORIG_HEAD and once against HEAD^2.
# These are post-merge's own invocations, not part of the pre-merge gate list.
POST_MERGE_CHECKS = ["check-version-bumped.py", "check-version-bumped.py"]

# A stub scanner: records that it ran, then exits with the code baked in here.
# It never reads the repository, so it can only ever report what this test told
# it to report.
_STUB = """#!/usr/bin/env python3
import os, sys
log = os.environ.get("GATE_TEST_LOG")
if log:
    with open(log, "a") as fh:
        fh.write({name!r} + "\\n")
sys.exit({code})
"""


sys.path.insert(0, str(Path(__file__).resolve().parent))
import prepush_grant_support  # noqa: E402  (R8 shared push-grant helper)


def _which(name):
    path = shutil.which(name)
    if path is None:  # pragma: no cover - environment defect
        raise unittest.SkipTest("required tool not on PATH: " + name)
    return path


class GateHarness:
    """A throwaway repo wired up exactly like a clone that ran
    `git config core.hooksPath .githooks`."""

    def __init__(self, exits=None, with_gate_bypass=True, cargo_exit=0,
                 cargo_missing=False):
        # .resolve() so paths match what git reports on macOS (/var ->
        # /private/var); otherwise the sentinel comparison would be testing
        # string normalisation rather than the hook.
        self.root = Path(tempfile.mkdtemp(prefix="gate-bypass-test-")).resolve()
        # OUTSIDE the repo: `git add -A` would otherwise commit it, and a
        # dirty ran.log blocks `git checkout`.
        self.log = self.root.parent / (self.root.name + "-ran.log")
        self.log.write_text("")
        self.env_extra_cleanup = self.log

        self.env = dict(
            PATH=os.environ.get("PATH", "/usr/bin:/bin"),
            HOME=str(self.root),
            TMPDIR=str(self.root),
            GATE_TEST_LOG=str(self.log),
            LC_ALL="C",
            GIT_CONFIG_NOSYSTEM="1",
            GIT_CONFIG_GLOBAL=os.devnull,
            GIT_TERMINAL_PROMPT="0",
            GIT_CEILING_DIRECTORIES=str(self.root.parent),
            GIT_AUTHOR_NAME="t",
            GIT_AUTHOR_EMAIL="t@example.invalid",
            GIT_COMMITTER_NAME="t",
            GIT_COMMITTER_EMAIL="t@example.invalid",
        )

        # The pre-push hook type-checks the pushed commits and BLOCKS when that
        # fails (f98de400, 2026-08-06). This harness sets HOME to a throwaway
        # dir, so the real `cargo` on PATH is the rustup shim with no ~/.rustup
        # to read a default toolchain from — it exits non-zero on every run, and
        # every test past that point failed for a reason having nothing to do
        # with what it asserts. Stub it, the same way the scanners are stubbed,
        # and prepend the stub dir so it wins over the real shim.
        #
        # `cargo_missing` keeps the hook's fail-closed "no cargo, so block"
        # branch reachable: an unconditional stub would delete that coverage,
        # which is the shape of weakening CLAUDE.md 4. forbids.
        stub_bin = self.root / ".stub-bin"
        stub_bin.mkdir()
        if not cargo_missing:
            cargo = stub_bin / "cargo"
            cargo.write_text("#!/bin/sh\nexit %d\n" % cargo_exit)
            cargo.chmod(0o755)
        self.env["PATH"] = str(stub_bin) + os.pathsep + self.env["PATH"]

        # .githooks/pre-commit runs the installed `injectguard staged` binary
        # (fea3dcd5e) and blocks fail-closed when it cannot find one. This
        # harness's throwaway HOME has no installed_plugins.json, so provide a
        # stub that behaves like a clean run: a verdict line and exit 0. It does
        # not log to GATE_TEST_LOG, so ran() still lists only the scanners.
        ig = self.ig_stub = stub_bin / "injectguard"
        ig.write_text(
            '#!/bin/sh\n'
            'case "$1" in staged) ;; *) exit 64;; esac\n'
            'echo "injectguard: prompt assets clean (stub)"\n'
            'exit 0\n'
        )
        ig.chmod(0o755)
        self.env["INJECTGUARD_BIN"] = str(ig)

        self._run([_which("git"), "init", "-q", "-b", "main", str(self.root)], cwd=None)

        (self.root / ".githooks").mkdir()
        for hook in HOOKS:
            dst = self.root / ".githooks" / hook
            shutil.copy2(_HOOKS_DIR / hook, dst)
            dst.chmod(0o755)
        # R8: the pre-push hook loads check-push-grant.py from its own dir. Install
        # the patched copy (isolated home OUTSIDE the repo) so the grant step
        # can be satisfied by prepush_grant_support.grant_for_stdin.
        self.grant_home = self.root.parent / (self.root.name + "-grant-home")
        self.grant_home.mkdir()
        prepush_grant_support.install_checker(self.root / ".githooks", self.grant_home)

        scripts = self.root / "scripts"
        scripts.mkdir()
        if with_gate_bypass:
            shutil.copy2(_SCRIPTS_DIR / "gate-bypass.py", scripts / "gate-bypass.py")
        for scanner in SCANNERS:
            self.set_stub(scanner, 0)
        # pre-push refuses any pushed commit whose TREE lacks
        # scripts/check-compile-fail.py (backlog 034b6620), so the stub has to
        # be committed by the seed commit below, not merely present on disk.
        self.set_stub("check-compile-fail.py", 0)

        self.git("config", "core.hooksPath", ".githooks")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "advice.detachedHead", "false")

        # Seed commit.  Made through the gate on purpose: it is also the control
        # for "a plain commit leaves nothing behind".
        (self.root / "seed.txt").write_text("seed\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "seed")
        self.clear_log()

        # Only now: the seed commit has to get through the gate.
        for scanner, code in (exits or {}).items():
            self.set_stub(scanner, code)

    # --- construction helpers ------------------------------------------
    def set_stub(self, scanner, code):
        target = self.root / "scripts" / scanner
        target.write_text(_STUB.format(name=scanner, code=code))
        target.chmod(0o755)

    def _run(self, argv, cwd="<root>", stdin=None, check=False):
        return subprocess.run(
            argv,
            cwd=str(self.root) if cwd == "<root>" else (str(cwd) if cwd else None),
            env=self.env,
            input=stdin,
            capture_output=True,
            text=True,
            check=check,
        )

    # --- git ------------------------------------------------------------
    def git(self, *args, cwd="<root>", check=True):
        proc = self._run([_which("git")] + list(args), cwd=cwd)
        if check and proc.returncode != 0:
            raise AssertionError(
                "git %s failed (%d)\n--- stdout ---\n%s\n--- stderr ---\n%s"
                % (" ".join(args), proc.returncode, proc.stdout, proc.stderr)
            )
        return proc

    def write(self, relpath, text, cwd=None):
        target = (Path(cwd) if cwd else self.root) / relpath
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def commit(self, message, *extra, cwd="<root>"):
        return self.git("commit", "-q", "-m", message, *extra, cwd=cwd, check=False)

    # --- state under test -------------------------------------------------
    @property
    def sentinel(self):
        return self.root / ".git" / "gate-verified-tree"

    @property
    def ledger(self):
        return self.root / ".git" / "gate-bypassed"

    def ledger_lines(self):
        if not self.ledger.exists():
            return []
        return [ln for ln in self.ledger.read_text().splitlines() if ln.strip()]

    def ran(self):
        return [ln for ln in self.log.read_text().splitlines() if ln]

    def clear_log(self):
        self.log.write_text("")

    # --- the consumers ----------------------------------------------------
    def gate_bypass(self, *args, cwd="<root>"):
        return self._run(
            [_which("python3"), str(self.root / "scripts" / "gate-bypass.py")]
            + list(args),
            cwd=cwd,
        )

    def pre_push(self, stdin=None, cwd="<root>"):
        # R3/F9: the grant step blocks a run with no ref lines. The default
        # (formerly an empty "manual run") is therefore the equivalent real
        # push line: HEAD over a new remote ref (remote sha all zeros).
        if stdin is None:
            head = self.git("rev-parse", "HEAD", cwd=cwd).stdout.strip()
            stdin = "refs/heads/main %s refs/heads/main %s\n" % (head, "0" * 40)
        prepush_grant_support.grant_for_stdin(self.grant_home, "/dev/null", stdin)
        return self._run(
            [str(self.root / ".githooks" / "pre-push"), "origin", "/dev/null"],
            cwd=cwd,
            stdin=stdin,
        )

    def pre_commit(self, cwd="<root>"):
        return self._run([str(self.root / ".githooks" / "pre-commit")], cwd=cwd)

    def cleanup(self):
        shutil.rmtree(self.root, ignore_errors=True)
        shutil.rmtree(self.grant_home, ignore_errors=True)
        try:
            self.log.unlink()
        except OSError:
            pass


class GateTestCase(unittest.TestCase):
    def harness(self, **kwargs):
        h = GateHarness(**kwargs)
        self.addCleanup(h.cleanup)
        return h

    def assertLedgerEmpty(self, h, why=""):
        self.assertEqual(
            h.ledger_lines(), [], "bypass ledger must be empty %s" % why
        )

    def assertLedgerHas(self, h, n, why=""):
        lines = h.ledger_lines()
        self.assertEqual(
            len(lines),
            n,
            "expected %d ledger entr(y/ies) %s, got:\n%s" % (n, why, "\n".join(lines)),
        )


# ---------------------------------------------------------------------------
# 1. The control case.  Without this, everything below is satisfied by a hook
#    that records every commit as a bypass.
# ---------------------------------------------------------------------------
class PlainCommitIsClean(GateTestCase):
    def test_plain_commit_leaves_ledger_empty(self):
        h = self.harness()
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        proc = h.commit("plain")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(h.ran(), SCANNERS, "every gate must have run")
        self.assertLedgerEmpty(h, "after a gated commit")
        self.assertFalse(
            h.ledger.exists(), "a gated commit must not even create the ledger"
        )

    def test_plain_commit_consumes_the_sentinel(self):
        """A surviving sentinel is what lets a LATER ungated commit of the same
        tree certify itself, so consuming it is load-bearing, not tidiness."""
        h = self.harness()
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        h.commit("plain")
        self.assertFalse(
            h.sentinel.exists(),
            "post-commit must consume the sentinel it matched; it is still at %s"
            % h.sentinel,
        )

    def test_precommit_writes_the_tree_and_the_head_it_judged_against(self):
        """Observed directly: run the hook alone and compare what it wrote
        against the tree git would commit and the HEAD it was judged at."""
        h = self.harness()
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        proc = h.pre_commit()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(h.sentinel.exists(), "green pre-commit must certify a tree")
        self.assertEqual(
            h.sentinel.read_text().split(),
            [
                h.git("write-tree").stdout.strip(),
                h.git("rev-parse", "HEAD").stdout.strip(),
            ],
            "the certificate must name the tree AND the HEAD it was judged "
            "against — two of the six gates read a diff, not a snapshot",
        )

    def test_certificate_does_not_survive_head_moving(self):
        """The certificate is a claim about a DIFF (tree vs HEAD), so it must
        stop being valid when HEAD moves underneath it.  Simulates the `pull`
        case from the hook's own comment: same index tree, different parent."""
        h = self.harness()
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        self.assertEqual(h.pre_commit().returncode, 0)
        old_head = h.git("rev-parse", "HEAD").stdout.strip()

        # Move HEAD forward without touching the index: a commit with the same
        # tree, made through plumbing so no hook runs and the sentinel survives.
        other_tree = h.git("rev-parse", "HEAD^{tree}").stdout.strip()
        new_head = h.git(
            "commit-tree", other_tree, "-p", old_head, "-m", "someone else's commit"
        ).stdout.strip()
        h.git("update-ref", "HEAD", new_head)
        self.assertTrue(h.sentinel.exists(), "precondition: certificate survived")

        h.commit("ungated at a HEAD the gate never judged", "--no-verify")
        self.assertLedgerHas(
            h,
            1,
            "the certified HEAD is not a parent of this commit, so the diff the "
            "gate judged is not the diff that was committed",
        )

    def test_blocked_precommit_certifies_nothing(self):
        """A red gate must not leave a certificate behind — that would let the
        very content it rejected be committed with --no-verify unrecorded."""
        h = self.harness(exits={"check-fail-open.py": 1})
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        proc = h.commit("blocked")
        self.assertNotEqual(proc.returncode, 0, "a red gate must block the commit")
        self.assertFalse(
            h.sentinel.exists(), "a blocked pre-commit must not write a sentinel"
        )


# ---------------------------------------------------------------------------
# 2. The bypass is recorded.
# ---------------------------------------------------------------------------
class NoVerifyIsRecorded(GateTestCase):
    def test_no_verify_lands_in_the_ledger(self):
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        proc = h.commit("bypassed", "--no-verify")
        self.assertEqual(proc.returncode, 0, "the bypass itself still succeeds")
        self.assertEqual(h.ran(), [], "no gate can have run under --no-verify")
        self.assertLedgerHas(h, 1, "after `git commit --no-verify`")
        sha = h.git("rev-parse", "HEAD").stdout.strip()
        entry = h.ledger_lines()[0]
        self.assertEqual(
            entry.split("\t")[0], sha, "the ledger must name the commit that was made"
        )
        self.assertEqual(entry.split("\t")[1], "bypassed")

    def test_no_verify_warns_loudly(self):
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        proc = h.commit("bypassed", "--no-verify")
        self.assertIn("UNGATED COMMIT", proc.stderr)
        self.assertIn("bypassed", proc.stderr)

    def test_repeated_bypasses_accumulate(self):
        h = self.harness()
        for i in range(3):
            h.write("a.txt", "ungated %d\n" % i)
            h.git("add", "-A")
            h.commit("bypassed %d" % i, "--no-verify")
        self.assertLedgerHas(h, 3, "after three bypasses")

    def test_cherry_pick_lands_in_the_ledger(self):
        """Replayed content was never inspected HERE, so it is a bypass."""
        h = self.harness()
        h.git("checkout", "-q", "-b", "feat")
        h.write("b.txt", "b\n")
        h.git("add", "-A")
        h.commit("feature")
        self.assertLedgerEmpty(h, "the feature commit itself was gated")
        h.git("checkout", "-q", "main")
        h.git("cherry-pick", "feat")
        self.assertLedgerHas(h, 1, "after cherry-pick")

    def test_rebase_lands_in_the_ledger(self):
        h = self.harness()
        h.git("checkout", "-q", "-b", "topic")
        h.write("t.txt", "t\n")
        h.git("add", "-A")
        h.commit("topic")
        h.git("checkout", "-q", "main")
        h.write("m.txt", "m\n")
        h.git("add", "-A")
        h.commit("main change")
        self.assertLedgerEmpty(h)
        h.git("checkout", "-q", "topic")
        h.git("rebase", "main")
        self.assertLedgerHas(h, 1, "after rebase replayed a commit")


# ---------------------------------------------------------------------------
# 3. Clearing.
# ---------------------------------------------------------------------------
class GreenRunClearsTheLedger(GateTestCase):
    def test_green_precommit_clears_and_reports_the_count(self):
        h = self.harness()
        for i in range(2):
            h.write("a.txt", "ungated %d\n" % i)
            h.git("add", "-A")
            h.commit("bypassed %d" % i, "--no-verify")
        self.assertLedgerHas(h, 2)

        h.write("a.txt", "gated\n")
        h.git("add", "-A")
        proc = h.commit("gated again")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertLedgerEmpty(h, "after a green run")
        self.assertIn("cleared 2 ungated commit(s)", proc.stderr)

    def test_red_precommit_does_not_clear(self):
        """Clearing is supposed to be a side effect of INSPECTION going green.
        A blocked run inspected the content and rejected it; clearing there
        would make a red gate the way to launder a bypass."""
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        h.commit("bypassed", "--no-verify")
        self.assertLedgerHas(h, 1)

        h.set_stub("check-doc-duplication.py", 1)
        h.write("a.txt", "more\n")
        h.git("add", "-A")
        proc = h.commit("attempt")
        self.assertNotEqual(proc.returncode, 0)
        self.assertLedgerHas(h, 1, "a red gate must not clear the ledger")

    def test_no_clear_flag_exists(self):
        """The absence is the design: a `--clear` flag would be a one-command
        bypass of the bypass detector."""
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        h.commit("bypassed", "--no-verify")
        proc = h.gate_bypass("--clear")
        self.assertNotEqual(proc.returncode, 0)
        self.assertLedgerHas(h, 1, "the ledger must survive an attempt to clear it")


# ---------------------------------------------------------------------------
# 4./5. The ledger consumer's three-valued verdict.
# ---------------------------------------------------------------------------
class GateBypassExitCodes(GateTestCase):
    def test_exit_zero_when_clean(self):
        h = self.harness()
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("no ungated commit outstanding", proc.stdout)

    def test_exit_one_while_outstanding(self):
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        h.commit("bypassed", "--no-verify")
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, proc.stderr)
        self.assertIn("bypassed", proc.stderr)

    def test_json_verdicts_match_the_exit_codes(self):
        h = self.harness()
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 0)
        self.assertEqual(json.loads(proc.stdout)["verdict"], "clean")

        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        h.commit("bypassed", "--no-verify")
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 1)
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["verdict"], "outstanding")
        self.assertEqual(len(payload["entries"]), 1)

    def test_undecodable_ledger_exits_two_not_zero(self):
        """The load-bearing one.  An unreadable ledger is NOT an empty ledger:
        collapsing it into exit 0 would make corrupting the file the cheapest
        way to clear it."""
        h = self.harness()
        h.ledger.write_bytes(b"\xff\xfe not utf-8 \x80\x81\n")
        proc = h.gate_bypass()
        self.assertEqual(
            proc.returncode,
            2,
            "an undecodable ledger must be UNDETERMINED, not clean\n"
            "--- stdout ---\n%s\n--- stderr ---\n%s" % (proc.stdout, proc.stderr),
        )
        self.assertIn("UNDETERMINED", proc.stderr)

    def test_undecodable_ledger_json_says_undetermined(self):
        h = self.harness()
        h.ledger.write_bytes(b"\xff\xfe\x80\n")
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 2)
        self.assertEqual(json.loads(proc.stdout)["verdict"], "undetermined")

    def test_unreadable_ledger_exits_two(self):
        """The other reachable shape of the same fault: the file exists but the
        process may not open it."""
        if os.geteuid() == 0:  # pragma: no cover - root ignores the mode bits
            self.skipTest("running as root: mode 000 is not enforced")
        h = self.harness()
        h.ledger.write_text("deadbeef\tsomething\n")
        h.ledger.chmod(0)
        self.addCleanup(h.ledger.chmod, stat.S_IRUSR | stat.S_IWUSR)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 2, proc.stderr)

    def test_outside_a_repository_exits_two(self):
        h = self.harness()
        outside = Path(tempfile.mkdtemp(prefix="gate-bypass-nonrepo-")).resolve()
        self.addCleanup(shutil.rmtree, str(outside), True)
        env = dict(h.env)
        env["GIT_CEILING_DIRECTORIES"] = str(outside.parent)
        proc = subprocess.run(
            [_which("python3"), str(h.root / "scripts" / "gate-bypass.py")],
            cwd=str(outside),
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(
            proc.returncode,
            2,
            "no repository means no verdict, which is not a clean verdict\n%s"
            % proc.stderr,
        )


# ---------------------------------------------------------------------------
# 6. pre-push has teeth.
# ---------------------------------------------------------------------------
class PrePushBlocks(GateTestCase):
    def test_allows_when_clean(self):
        """Control: a hook that always blocked would satisfy the rest."""
        h = self.harness()
        proc = h.pre_push()
        self.assertEqual(
            proc.returncode,
            0,
            "a clean ledger must not block the push\n--- stderr ---\n%s" % proc.stderr,
        )

    def test_blocks_while_outstanding(self):
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        h.commit("bypassed", "--no-verify")
        proc = h.pre_push()
        self.assertNotEqual(
            proc.returncode, 0, "an outstanding bypass must stop the push"
        )
        self.assertIn("pre-push: blocked", proc.stderr)
        self.assertIn("bypassed", proc.stderr)

    def test_blocks_when_the_checker_is_absent(self):
        """'Cannot check' is not 'clean' — this is the branch that would rot
        into a no-op the moment someone deleted the script."""
        h = self.harness(with_gate_bypass=False)
        proc = h.pre_push()
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("cannot check for ungated commits", proc.stderr)

    def test_blocks_on_an_undecodable_ledger(self):
        """exit 2 from the checker must block just as exit 1 does."""
        h = self.harness()
        h.ledger.write_bytes(b"\xff\xfe\x80\n")
        proc = h.pre_push()
        self.assertNotEqual(
            proc.returncode, 0, "undetermined must block, not wave the push through"
        )

    def test_unblocks_after_a_green_run(self):
        """The block must be escapable by doing the right thing, or people will
        route around the whole mechanism."""
        h = self.harness()
        h.write("a.txt", "ungated\n")
        h.git("add", "-A")
        h.commit("bypassed", "--no-verify")
        self.assertNotEqual(h.pre_push().returncode, 0)
        h.write("a.txt", "gated\n")
        h.git("add", "-A")
        h.commit("gated")
        self.assertEqual(h.pre_push().returncode, 0, "a green run must unblock")


# ---------------------------------------------------------------------------
# 7. Merges.
# ---------------------------------------------------------------------------
class MergeCommits(GateTestCase):
    def _merge_setup(self, h):
        h.git("checkout", "-q", "-b", "feat")
        h.write("b.txt", "b\n")
        h.git("add", "-A")
        h.commit("feature")
        h.git("checkout", "-q", "main")
        h.write("m.txt", "m\n")
        h.git("add", "-A")
        h.commit("main change")
        h.clear_log()
        self.assertLedgerEmpty(h, "before the merge")

    def test_true_merge_does_not_land_in_the_ledger(self):
        h = self.harness()
        self._merge_setup(h)
        h.git("merge", "--no-ff", "-m", "merge feat", "feat")
        self.assertLedgerEmpty(
            h,
            "a merge commit goes through pre-merge-commit, so it is gated, not "
            "bypassed",
        )

    def test_pre_merge_commit_actually_runs_the_gates(self):
        """The ledger being empty is not enough on its own — it would also be
        empty if nothing ran and nothing recorded.  Observe the gates."""
        h = self.harness()
        self._merge_setup(h)
        h.git("merge", "--no-ff", "-m", "merge feat", "feat")
        self.assertEqual(
            h.ran(),
            SCANNERS + POST_MERGE_CHECKS,
            "pre-merge-commit must run the same gate list (then post-merge "
            "runs its version-collision checks)",
        )

    def test_a_red_gate_blocks_a_merge_commit(self):
        h = self.harness()
        self._merge_setup(h)
        # The prompt-injection gate is now the injectguard binary (fea3dcd5e):
        # turn its stub into a finding (exit 1) instead of a scanner stub.
        h.ig_stub.write_text(
            '#!/bin/sh\necho "injectguard: stub finding"\nexit 1\n'
        )
        proc = h.git("merge", "--no-ff", "-m", "merge feat", "feat", check=False)
        self.assertNotEqual(
            proc.returncode, 0, "a red gate must stop a merge commit too"
        )

    def test_a_true_merge_consumes_its_certificate(self):
        """`.githooks/post-merge` exists because post-commit does NOT run on a
        merge.  Without it pre-merge-commit's certificate is never consumed and
        survives on disk, where a later `--no-verify` commit of the same tree
        matches it and goes unrecorded.

        Inverted from KNOWN DEFECT `merge_leaves_a_stale_sentinel_behind`; the
        inversion is what proves the fix.
        """
        h = self.harness()
        self._merge_setup(h)
        self.assertFalse(h.sentinel.exists(), "precondition: no certificate yet")

        h.git("merge", "--no-ff", "-m", "merge feat", "feat")
        self.assertFalse(
            h.sentinel.exists(),
            "post-merge must consume the certificate pre-merge-commit wrote",
        )

        # And so the collapse trick no longer works: reduce the merge to an
        # ordinary commit with --no-verify and there is nothing to certify it.
        h.git("reset", "-q", "--soft", "HEAD~1")
        proc = h.commit("ungated re-commit of the merge tree", "--no-verify")
        self.assertEqual(proc.returncode, 0)
        self.assertLedgerHas(h, 1, "the re-commit is a bypass and must be recorded")

    def test_a_fast_forward_merge_is_not_read_as_a_bypass(self):
        """post-merge also runs for a fast-forward, which creates no commit and
        therefore no certificate.  An absent sentinel must not be recorded as a
        bypass there, or every `git pull` would fill the ledger."""
        h = self.harness()
        h.git("checkout", "-q", "-b", "feat")
        h.write("b.txt", "b\n")
        h.git("add", "-A")
        h.commit("feature")
        h.git("checkout", "-q", "main")
        h.clear_log()
        self.assertLedgerEmpty(h, "before the merge")

        h.git("merge", "--ff-only", "feat")
        self.assertLedgerEmpty(h, "a fast-forward creates no commit to certify")

    def test_merge_with_no_verify_is_recorded_and_blocks_the_push(self):
        """`git merge --no-ff --no-verify` skips pre-merge-commit, so the merge
        is genuinely ungated — that cannot be prevented.  post-merge survives
        the flag, so it can still be made impossible to hide.

        Inverted from KNOWN DEFECT `merge_with_no_verify_is_never_recorded`.
        """
        h = self.harness()
        self._merge_setup(h)

        h.git("merge", "--no-ff", "--no-verify", "-m", "ungated merge", "feat")
        self.assertEqual(
            h.ran(),
            POST_MERGE_CHECKS,
            "precondition: no pre-merge gate ran (only post-merge's checks)",
        )
        self.assertLedgerHas(h, 1, "the ungated merge must reach the ledger")
        self.assertNotEqual(
            h.pre_push().returncode, 0, "and pre-push must refuse to push it"
        )


# ---------------------------------------------------------------------------
# 8. The sentinel is per-worktree.
# ---------------------------------------------------------------------------
class SentinelIsPerWorktree(GateTestCase):
    def _add_worktree(self, h):
        other = h.root.parent / (h.root.name + "-wt")
        self.addCleanup(shutil.rmtree, str(other), True)
        h.git("worktree", "add", "-q", "-b", "other", str(other))
        return other

    def test_sentinels_live_at_distinct_paths(self):
        h = self.harness()
        other = self._add_worktree(h)
        a = h.git("rev-parse", "--git-dir").stdout.strip()
        b = h.git("rev-parse", "--git-dir", cwd=other).stdout.strip()
        self.assertNotEqual(a, b, "linked worktrees must have distinct git dirs")
        # `--git-common-dir` can be relative; resolve each against ITS OWN
        # worktree, not against this process's cwd.
        common_a = (h.root / h.git("rev-parse", "--git-common-dir").stdout.strip()).resolve()
        common_b = (
            other / h.git("rev-parse", "--git-common-dir", cwd=other).stdout.strip()
        ).resolve()
        self.assertEqual(
            common_a, common_b, "the LEDGER, by contrast, is shared"
        )

    def test_one_worktree_cannot_certify_anothers_identical_tree(self):
        """The sharp version.  Both worktrees stage byte-identical content from
        the same base, so their index trees hash the SAME.  If the sentinel were
        repo-wide, worktree A's green run would certify worktree B's ungated
        commit and the ledger would stay empty."""
        h = self.harness()
        other = self._add_worktree(h)

        h.write("shared.txt", "identical\n")
        h.git("add", "-A")
        h.write("shared.txt", "identical\n", cwd=other)
        h.git("add", "-A", cwd=other)

        tree_a = h.git("write-tree").stdout.strip()
        tree_b = h.git("write-tree", cwd=other).stdout.strip()
        self.assertEqual(
            tree_a,
            tree_b,
            "test precondition: the two indexes must hash to the same tree, or "
            "this proves nothing about sharing",
        )

        # A goes green and certifies the tree, but does not commit.
        proc = h.pre_commit()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(h.sentinel.exists())

        # B commits that same tree WITHOUT the gate.
        proc = h.commit("ungated in the other worktree", "--no-verify", cwd=other)
        self.assertEqual(proc.returncode, 0, proc.stderr)

        self.assertLedgerHas(
            h,
            1,
            "worktree B's ungated commit must be recorded even though worktree "
            "A holds a green certificate for the identical tree",
        )
        self.assertTrue(
            h.sentinel.exists(),
            "worktree B must not consume worktree A's certificate either",
        )



# ---------------------------------------------------------------------------
# KNOWN DEFECTS — observed, wrong, and pinned here so they cannot be forgotten.
#
# These tests assert the CURRENT, DEFECTIVE behaviour.  They are green today by
# construction; each one must be INVERTED when its defect is fixed, and the
# inversion is what proves the fix.  Nothing here is an endorsement.
# ---------------------------------------------------------------------------
class KnownDefects(GateTestCase):
    def test_DEFECT_stale_sentinel_certifies_a_later_ungated_commit(self):
        """DEFECT (severity: medium — reduced, not closed, by the HEAD binding).
        pre-commit writes the certificate, post-commit consumes it — but if a
        green pre-commit run is NOT followed by a commit, the certificate
        survives on disk with no expiry.  A later `--no-verify` commit of the
        same (tree, parent) pair matches it and is never recorded.

        Binding HEAD into the certificate closed the variant where HEAD moves in
        between (pinned above by
        `test_certificate_does_not_survive_head_moving`).  It does NOT close the
        common case where HEAD has not moved, which is what this reproduces:
        a commit aborted at the message editor — an everyday accident, since the
        gates run BEFORE the editor opens — leaves a live certificate, and the
        very next `--no-verify` commit walks through on it.

        The content is arguably the same content the gate judged, so this is not
        by itself an unexamined-content hole.  What it IS: the ledger's stated
        meaning ("this commit did not go through the gate") becomes false, and
        the certificate has no lifetime bound at all — nothing stops it being
        reused an hour or a day later, by a different operation, as long as the
        pair still matches.

        Fix direction: give the certificate a lifetime (pid of the git process,
        or an mtime bound), so it can only certify the commit it was written for.
        """
        h = self.harness()
        h.write("a.txt", "content\n")
        h.git("add", "-A")

        env = dict(h.env, GIT_EDITOR="true")  # empty message -> commit aborts
        aborted = subprocess.run(
            [_which("git"), "commit"],
            cwd=str(h.root),
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(aborted.returncode, 0, "precondition: the commit aborted")
        self.assertEqual(h.ran(), SCANNERS, "precondition: the gates did run")
        self.assertTrue(
            h.sentinel.exists(),
            "precondition: a certificate survived a commit that never happened",
        )

        proc = h.commit("ungated, but certified by a stale sentinel", "--no-verify")
        self.assertEqual(proc.returncode, 0)
        self.assertEqual(
            h.ledger_lines(),
            [],
            "DEFECT PINNED: the ungated commit was NOT recorded. When this is "
            "fixed, this assertion must become assertLedgerHas(h, 1).",
        )
        self.assertNotIn("UNGATED COMMIT", proc.stderr)

    def test_DEFECT_a_green_run_clears_content_it_never_inspected(self):
        """DEFECT (severity: high).  The ledger is cleared by a green run over
        the CURRENT index.  The bypassed COMMIT's content is never re-examined,
        and for any diff-based gate the bypass actively helps: once the change
        is in HEAD, a gate that compares against HEAD sees nothing to complain
        about.

        Modelled here with a stub that is red exactly while a file differs from
        HEAD — the shape of scripts/check-version-bumped.py, whose --base
        defaults to HEAD.  Sequence: the gate is red, the author bypasses it,
        and the very next commit goes green *because* the bypass moved the
        violation into HEAD.  The ledger clears; the ungated commit is now
        pushable and was never inspected.
        """
        h = self.harness()
        # A stub that fails while `guarded.txt` differs from HEAD.
        (h.root / "scripts" / "check-version-bumped.py").write_text(
            "#!/usr/bin/env python3\n"
            "import os, subprocess, sys\n"
            "log = os.environ.get('GATE_TEST_LOG')\n"
            "if log:\n"
            "    open(log, 'a').write('check-version-bumped.py\\n')\n"
            "d = subprocess.run(['git', 'diff', '--cached', '--name-only', 'HEAD',\n"
            "                    '--', 'guarded.txt'], capture_output=True, text=True)\n"
            "sys.exit(1 if d.stdout.strip() else 0)\n"
        )
        (h.root / "scripts" / "check-version-bumped.py").chmod(0o755)

        h.write("guarded.txt", "violation\n")
        h.git("add", "-A")
        blocked = h.commit("should be blocked")
        self.assertNotEqual(blocked.returncode, 0, "precondition: the gate is red")

        h.commit("bypassed the red gate", "--no-verify")
        self.assertLedgerHas(h, 1, "precondition: the bypass was recorded")

        # Any subsequent commit now goes green: guarded.txt no longer differs
        # from HEAD, because the bypass put it there.
        h.write("unrelated.txt", "harmless\n")
        h.git("add", "-A")
        proc = h.commit("unrelated, and green")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(
            h.ledger_lines(),
            [],
            "DEFECT PINNED: the ledger cleared without the bypassed content "
            "ever being inspected — the bypass is what made the gate green.",
        )
        self.assertEqual(h.pre_push().returncode, 0, "DEFECT PINNED: and it pushes")

    def test_FIXED_documented_status_flag_does_not_exist(self):
        """DEFECT (severity: low, but it is the docstring-lies class).
        `.githooks/post-commit` tells the reader to run

            python3 scripts/gate-bypass.py --status

        and `scripts/gate-bypass.py`'s own header says "The teeth are in
        `scripts/gate-bypass.py --status`".  argparse has no such option; the
        command exits 2 with a usage error.  A reader who follows the printed
        instruction sees UNDETERMINED-coloured failure and cannot tell it apart
        from a real one, because 2 is also the undetermined code.

        FIXED (backlog 25692f6e): the hook now cites the bare invocation and
        `--json`; `--status` is still rejected, so the hook must not name it.
        """
        h = self.harness()
        proc = h.gate_bypass("--status")
        self.assertEqual(proc.returncode, 2)
        self.assertIn("unrecognized arguments: --status", proc.stderr)
        self.assertNotIn(
            "no ungated commit outstanding",
            proc.stdout,
            "DEFECT PINNED: the documented invocation does not work",
        )

        hook_text = (_HOOKS_DIR / "post-commit").read_text()
        self.assertNotIn(
            "gate-bypass.py --status",
            hook_text,
            "the hook still prints an invocation that does not exist",
        )

    def test_FIXED_a_ledger_line_with_no_commit_id_is_undetermined(self):
        """DEFECT (severity: low, but it is a dead fail-closed branch).
        `scripts/gate-bypass.py` has an explicit guard:

            sha, _, subject = line.partition("\t")
            if not sha:
                raise Undetermined(... "has no commit id")

        It can never fire.  Two lines above, `line = line.strip()` removes the
        leading tab, so a line whose commit-id field is empty becomes a line
        whose commit id is the SUBJECT.  The malformed entry is then reported as
        a perfectly ordinary outstanding commit — exit 1, not exit 2 — and the
        printed "commit id" is the first twelve characters of the subject.

        Not exploitable on its own (1 blocks as hard as 2 does), but it is a
        guard the author believes exists and does not, and it mis-identifies the
        commit in the message a human is meant to act on.

        FIXED by backlog a7bf3cca: every entry's commit id is now validated as
        hex before reachability is judged, so the subject-as-sha line is
        reported as undetermined (exit 2), as this pin said it must become.
        """
        h = self.harness()
        h.ledger.write_text("\tsubject with no sha\n")
        proc = h.gate_bypass()
        self.assertEqual(
            proc.returncode,
            2,
            "a ledger line with no commit id must be undetermined, not an ordinary entry",
        )
        self.assertIn("is not a commit id", proc.stderr)


# ---------------------------------------------------------------------------
# N. `git commit --amend` — the certificate binds (tree, HEAD), and an amend
#    moves HEAD out from under a certificate that WAS honestly earned.
#
# This is a false POSITIVE that fails CLOSED, and it is the DOCUMENTED design:
# `.githooks/pre-commit` (the comment above its certificate write) states that
# an amend "is recorded as ungated. That is a false positive which fails
# CLOSED, and one green pre-commit over a non-empty staged diff clears it".
#
# USER RULING 2026-10-15 (backlog 5d7867f0): keep that design. The earlier
# class here (AmendIsNotABypass, c03c585d, backlog 6267bfbe) asserted the
# opposite -- that a gated amend must leave the ledger empty -- and was red on
# main. Every relaxation that would make it green is a carve-out in post-commit
# that the ruling rejects (see class 12 below for why a one-sided carve-out
# certifies content nobody inspected). The tests now pin the design in BOTH
# halves: the amend IS recorded, and the documented exit (a green pre-commit
# over a non-empty staged diff) really does clear it -- so a hook that recorded
# amends and could never clear them, or cleared them without inspecting
# anything, still fails here.
# ---------------------------------------------------------------------------
class AmendIsRecordedFailClosed(GateTestCase):
    def test_amend_runs_every_gate(self):
        """Precondition for the test below: the amend really is inspected.

        If amend did not run the gates, recording it would be CORRECT and there
        would be no defect — so this must be established first, separately, or
        the failing test below proves nothing.
        """
        h = self.harness()
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        self.assertEqual(h.commit("first").returncode, 0)

        h.write("a.txt", "two\n")
        h.git("add", "-A")
        # Only the amend's own scanner runs may be counted: the log
        # accumulates across commits, so the seed commit's run is cleared
        # out first. Without this the assertion below compares 28 entries
        # against 14 and fails for a reason that has nothing to do with amend.
        h.clear_log()
        proc = h.commit("first", "--amend")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(
            h.ran(), SCANNERS, "every gate must have run for the amend itself"
        )

    def _gated_amend(self, h):
        """Seed a gated commit C1, then amend it through the (green) gate.
        Returns the commit the amend produced."""
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        self.assertEqual(h.commit("first").returncode, 0)
        self.assertLedgerEmpty(h, "precondition: the seed commit was gated")

        h.write("a.txt", "two\n")
        h.git("add", "-A")
        proc = h.commit("first", "--amend")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return h.git("rev-parse", "HEAD").stdout.strip()

    def test_amend_of_a_gated_commit_is_recorded_as_ungated(self):
        """The documented fail-closed false positive (user ruling 2026-10-15).

        Mechanism: pre-commit certifies (tree, HEAD) where HEAD is the commit
        being amended, C1. The commit git then writes replaces C1, so its parent
        is C0 -- C1 is not among its parents, the certified HEAD does not match,
        and post-commit records the amend. That is the design: post-commit does
        not trust any "this was an amend" signal to waive the parent match.
        """
        h = self.harness()
        amended = self._gated_amend(h)
        self.assertLedgerHas(
            h,
            1,
            "the amend re-parents away from the certified HEAD, so by design "
            "(.githooks/pre-commit, user ruling 2026-10-15) it is recorded",
        )
        self.assertEqual(
            h.ledger_lines()[0].split("\t")[0],
            amended,
            "the ledger must name the commit the amend produced",
        )

    def test_next_green_precommit_over_a_staged_diff_clears_the_amend(self):
        """The other half of the documented design: the false positive is
        cleared by one green pre-commit over a NON-EMPTY staged diff, because
        the amended commit is an ancestor of the HEAD that run judges against.
        Without this half, recording amends would make the ledger unclearable
        by ordinary work, which is not what the design promises.
        """
        h = self.harness()
        amended = self._gated_amend(h)
        self.assertLedgerHas(h, 1, "precondition: the amend was recorded")

        # Control: an EMPTY staged diff inspected nothing and must keep it.
        proc = h.pre_commit()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertLedgerHas(
            h, 1, "an empty staged diff inspected nothing; the entry must stay"
        )

        h.write("b.txt", "next change\n")
        h.git("add", "-A")
        proc = h.pre_commit()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(
            h.git("merge-base", "--is-ancestor", amended, "HEAD", check=False).returncode,
            0,
            "precondition: the amended commit is an ancestor of the judged HEAD",
        )
        self.assertLedgerEmpty(
            h, "a green pre-commit over a non-empty staged diff clears the amend"
        )
        self.assertIn("cleared 1 ungated commit(s)", proc.stderr)



# ---------------------------------------------------------------------------
# 12. The certificate names a DIFF, and two different operations can wear its
#     clothes.
#
# The certificate is the pair (tree that was inspected, HEAD it was inspected
# against), so "this commit was gated" means: same tree, and the commit sits on
# the certified HEAD.  An amend legitimately breaks the second half -- the
# commit it replaces was the certified HEAD, and the replacement is a sibling of
# it, not a child (see AmendIsRecordedFailClosed above) -- so any relaxation for amend
# has to answer TWO questions that are easy to conflate:
#
#     was this an amend at all?         -- the reflog's `commit (amend):` marker
#     was it an amend of THE certified  -- the replaced commit, i.e. HEAD@{1},
#     commit?                              equals the certified HEAD
#
# Neither question answers the other, and each one alone is satisfiable by a
# commit whose content the gate never inspected.  The two tests below construct
# exactly those two commits.  Both must be RECORDED: in each, the diff that was
# committed is not the diff that was judged, which is the literal meaning of
# "never inspected".  Each is GREEN against .githooks as it stands -- they are
# not defect pins; they are the two observations that make a one-sided amend
# carve-out (present or future) distinguishable from a two-sided one.
#
# Under the user ruling of 2026-10-15 (backlog 5d7867f0) there is NO amend
# carve-out at all: every amend is recorded (class N above). These two tests
# still hold under that design and are kept as the guard against a one-sided
# carve-out being reintroduced.
# ---------------------------------------------------------------------------
class CertificateBindsTheDiffNotTheOperation(GateTestCase):
    def _certificate(self, h):
        """The (tree, head) pre-commit wrote.  Read BEFORE the commit that will
        consume it: post-commit deletes the sentinel as it decides."""
        self.assertTrue(h.sentinel.exists(), "precondition: a certificate exists")
        fields = h.sentinel.read_text().split()
        self.assertEqual(
            len(fields), 2, "certificate must name a tree AND a head: %r" % fields
        )
        return fields[0], fields[1]

    def _reflog_subject(self, h):
        return h.git("reflog", "-1", "--format=%gs", "HEAD").stdout.strip()

    def test_amend_certified_against_another_head_is_recorded(self):
        """Catches a post-commit that trusts the `commit (amend):` reflog marker
        on its own.  The marker says HOW the commit was made; it does not say
        that the commit being replaced is the one the gate judged.  Here the
        gate inspected this tree as a diff against C0, and what got committed is
        that tree as a diff against C1 -- a diff nothing ever looked at -- so it
        must be recorded even though the operation really was an amend.
        """
        h = self.harness()
        c0 = h.git("rev-parse", "HEAD").stdout.strip()
        c0_tree = h.git("rev-parse", "HEAD^{tree}").stdout.strip()

        # The gate goes green over the index while HEAD is C0, so it judged the
        # diff C0 -> tree.
        h.write("a.txt", "one\n")
        h.git("add", "-A")
        self.assertEqual(h.pre_commit().returncode, 0)
        certified_tree, certified_head = self._certificate(h)
        self.assertEqual(certified_head, c0, "precondition: the certificate names C0")

        # Two commits land underneath.  Plumbing, so no hook runs, the index is
        # untouched and the certificate survives -- same technique as
        # test_certificate_does_not_survive_head_moving.  Two, not one: amending
        # a commit whose parent were C0 would put the certified HEAD back among
        # the new commit's parents and the certificate would match honestly.
        c1 = h.git(
            "commit-tree", c0_tree, "-p", c0, "-m", "someone else's commit"
        ).stdout.strip()
        c2 = h.git(
            "commit-tree", c0_tree, "-p", c1, "-m", "and another"
        ).stdout.strip()
        h.git("update-ref", "HEAD", c2)

        proc = h.commit("amended", "--amend", "--no-verify")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        head = h.git("rev-parse", "HEAD").stdout.strip()
        parents = h.git("rev-parse", "HEAD^@").stdout.split()
        self.assertEqual(
            h.git("rev-parse", "HEAD^{tree}").stdout.strip(),
            certified_tree,
            "precondition: the certified TREE must match what was committed, or "
            "the tree comparison decides this case and nothing here is exercised",
        )
        self.assertEqual(parents, [c1], "precondition: the amend re-parented onto C1")
        self.assertNotIn(
            certified_head,
            parents,
            "precondition: the certified HEAD is not a parent, so the ordinary "
            "match cannot be what decides this",
        )
        subject = self._reflog_subject(h)
        self.assertTrue(
            subject.startswith("commit (amend):"),
            "precondition: git recorded this as an amend, so the amend marker "
            "alone WOULD certify it; observed subject: %r" % subject,
        )
        self.assertNotEqual(
            h.git("rev-parse", "HEAD@{1}").stdout.strip(),
            certified_head,
            "precondition: the commit that was replaced is NOT the certified "
            "one -- that is the whole difference from an honest amend",
        )

        self.assertLedgerHas(
            h,
            1,
            "the gate judged this tree against C0 and the commit that landed "
            "sits on C1, so the diff committed was never inspected",
        )
        self.assertEqual(
            h.ledger_lines()[0].split("\t")[0],
            head,
            "the ledger must name the commit the amend produced",
        )

    def test_non_amend_commit_one_reflog_step_from_the_certified_head_is_recorded(self):
        """Catches a post-commit that trusts `HEAD@{1} == certified HEAD` on its
        own.  HEAD@{1} is only the previous entry in a log that can have holes:
        a ref update issued from a SECOND worktree moves this worktree's HEAD
        without writing anything to its reflog, and then the certified commit is
        what HEAD@{1} resolves to -- even though no amend happened and the
        commit that landed sits on a different parent entirely.

        Same family as test_certificate_does_not_survive_head_moving: a
        certificate earned against one HEAD, spent on a commit made against
        another.  The only difference is that the HEAD move left no reflog
        entry, which is exactly what makes the reflog agree.
        """
        h = self.harness()
        c0 = h.git("rev-parse", "HEAD").stdout.strip()

        h.write("a.txt", "one\n")
        h.git("add", "-A")
        self.assertEqual(h.commit("first").returncode, 0)
        c1 = h.git("rev-parse", "HEAD").stdout.strip()
        self.assertLedgerEmpty(h, "precondition: that commit went through the gate")

        # The gate goes green over a second change, judged as a diff against C1.
        h.write("a.txt", "two\n")
        h.git("add", "-A")
        self.assertEqual(h.pre_commit().returncode, 0)
        certified_tree, certified_head = self._certificate(h)
        self.assertEqual(certified_head, c1, "precondition: the certificate names C1")

        # A parallel session rewinds the branch (CLAUDE.md #8: another session is
        # always assumed).  Issued from the OTHER worktree on purpose: git logs
        # HEAD's reflog only for the worktree whose own HEAD it is updating, so
        # this worktree's HEAD changes value silently, leaving C1 as the newest
        # thing its reflog knows about.
        other = h.root.parent / (h.root.name + "-wt")
        self.addCleanup(shutil.rmtree, str(other), True)
        h.git("worktree", "add", "-q", "-b", "side", str(other), c0)
        h.git("update-ref", "refs/heads/main", c0, cwd=other)
        self.assertEqual(
            h.git("rev-parse", "HEAD").stdout.strip(),
            c0,
            "precondition: this worktree's HEAD was rewound to C0",
        )

        self.assertEqual(
            h.git("log", "-g", "-1", "--format=%H", "HEAD").stdout.strip(),
            c1,
            "precondition: the newest reflog entry is still C1 (the rewind was "
            "not logged)",
        )
        proc = h.commit("ungated onto a parent the gate never judged", "--no-verify")
        self.assertEqual(proc.returncode, 0, proc.stderr)

        head = h.git("rev-parse", "HEAD").stdout.strip()
        parents = h.git("rev-parse", "HEAD^@").stdout.split()
        self.assertEqual(
            h.git("rev-parse", "HEAD^{tree}").stdout.strip(),
            certified_tree,
            "precondition: the certified TREE must match what was committed, or "
            "the tree comparison decides this case and nothing here is exercised",
        )
        self.assertEqual(parents, [c0], "precondition: the commit was made on C0")
        self.assertNotIn(
            certified_head,
            parents,
            "precondition: the certified HEAD is not a parent, so the ordinary "
            "match cannot be what decides this",
        )
        subject = self._reflog_subject(h)
        self.assertTrue(
            subject.startswith("commit:"),
            "precondition: git recorded an ordinary commit, NOT an amend; "
            "observed subject: %r" % subject,
        )
        # Read reflog entries directly: git 2.43 `rev-parse HEAD@{1}` gives C0 here, not entry 2.
        self.assertEqual(
            h.git("log", "-g", "--format=%H", "HEAD").stdout.split()[1],
            certified_head,
            "precondition: the reflog gap must leave the certified commit one "
            "step back, so the HEAD@{1} test alone WOULD certify this commit",
        )

        self.assertLedgerHas(
            h,
            1,
            "the gate judged this tree against C1 and the commit that landed "
            "sits on C0, so the diff committed was never inspected",
        )
        self.assertEqual(
            h.ledger_lines()[0].split("\t")[0],
            head,
            "the ledger must name the commit that was made",
        )



# ---------------------------------------------------------------------------
# Unreachable ledger entries (backlog a7bf3cca).
#
# A ledger entry whose commit is reachable from NO ref (a pre-rebase commit
# kept alive only by the reflog — observed instance b77286119dc3) can never be
# cleared, because clearing needs a green pre-commit whose HEAD contains it, and
# it can never be pushed either.  It blocked every push forever.
#
# Contract under test (written independently of the fix):
#   1. reachable from >=1 ref (for-each-ref: heads/remotes/tags, NOT reflogs)
#      -> outstanding, exit 1                               [control]
#   2. present in the object store, reachable from no ref -> NOT outstanding;
#      exit 0 when it is the only entry; still LISTED as unreachable in the
#      human and --json output; NOT removed from the ledger file
#   3. reachability cannot be determined (git fails, malformed sha) -> never
#      exit 0. A full-length id whose object is definitively MISSING was in
#      this list until the 2026-10-20 user ruling (backlog 860c43db); it is
#      now listed as unreachable — see MissingObjectLedgerEntries below.
#   4. made reachable again -> outstanding again
#   5. one reachable + one unreachable -> exit 1
# ---------------------------------------------------------------------------
class UnreachableLedgerEntries(GateTestCase):
    # --- fixtures ---------------------------------------------------------
    def _bypass_commit(self, h, name, subject):
        h.write(name, subject + "\n")
        h.git("add", "-A")
        proc = h.commit(subject, "--no-verify")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return h.git("rev-parse", "HEAD").stdout.strip()

    def _orphaned_bypass(self, h, subject="orphaned-bypass"):
        """A --no-verify commit on a branch that is then deleted: it lands in
        the ledger, survives in the object store and the HEAD reflog, and is
        reachable from no ref — the shape of b77286119dc3."""
        h.git("checkout", "-q", "-b", "doomed")
        sha = self._bypass_commit(h, "orphan.txt", subject)
        h.git("checkout", "-q", "main")
        h.git("branch", "-q", "-D", "doomed")
        self.assertUnreachableButPresent(h, sha)
        self.assertIn(sha, self._ledger_shas(h), "precondition: the bypass was recorded")
        return sha

    def _ledger_shas(self, h):
        return [ln.split("\t")[0] for ln in h.ledger_lines()]

    # --- anti-vacuity -------------------------------------------------------
    def assertUnreachableButPresent(self, h, sha):
        self.assertEqual(
            h.git("cat-file", "-e", sha + "^{commit}", check=False).returncode,
            0,
            "anti-vacuity: the commit must still exist in the object store, "
            "otherwise this is the missing-object case, not the unreachable one",
        )
        contains = h.git("for-each-ref", "--contains", sha).stdout.strip()
        self.assertEqual(
            contains, "", "anti-vacuity: no ref may contain %s, got:\n%s" % (sha, contains)
        )
        # It must be reflog-reachable, like the real instance — otherwise the
        # fixture would not reproduce the "kept alive only by the reflog" shape.
        reflog = h.git("reflog", "--format=%H").stdout.split()
        self.assertIn(sha, reflog, "anti-vacuity: the commit survives in the reflog")

    def assertReachable(self, h, sha):
        contains = h.git("for-each-ref", "--contains", sha).stdout.strip()
        self.assertNotEqual(contains, "", "anti-vacuity: some ref must contain %s" % sha)

    def _out(self, proc):
        return "--- exit %d ---\n--- stdout ---\n%s\n--- stderr ---\n%s" % (
            proc.returncode, proc.stdout, proc.stderr)

    # --- 1. control: reachable stays outstanding ----------------------------
    def test_reachable_from_a_branch_stays_outstanding(self):
        h = self.harness()
        sha = self._bypass_commit(h, "a.txt", "on-main")
        self.assertReachable(h, sha)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))
        self.assertIn(sha[:12], proc.stderr)

    def test_reachable_only_from_a_non_current_branch_stays_outstanding(self):
        h = self.harness()
        h.git("checkout", "-q", "-b", "side")
        sha = self._bypass_commit(h, "a.txt", "on-side")
        h.git("checkout", "-q", "main")
        self.assertReachable(h, sha)
        self.assertNotEqual(
            h.git("merge-base", "--is-ancestor", sha, "HEAD", check=False).returncode,
            0, "precondition: NOT an ancestor of HEAD — only of another branch")
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))

    def test_reachable_only_from_a_tag_stays_outstanding(self):
        h = self.harness()
        sha = self._orphaned_bypass(h)
        h.git("tag", "keep", sha)
        self.assertReachable(h, sha)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))

    def test_reachable_only_from_a_remote_tracking_ref_stays_outstanding(self):
        h = self.harness()
        sha = self._orphaned_bypass(h)
        h.git("update-ref", "refs/remotes/origin/doomed", sha)
        self.assertReachable(h, sha)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))

    def test_reachable_only_from_a_detached_HEAD_stays_outstanding(self):
        """Not spelled out by the contract (for-each-ref does not list HEAD),
        but a commit made on a detached HEAD IS pushable
        (`git push origin HEAD:main`); clearing it would be a fail-open."""
        h = self.harness()
        h.git("checkout", "-q", "--detach")
        sha = self._bypass_commit(h, "a.txt", "detached-bypass")
        self.assertEqual(h.git("for-each-ref", "--contains", sha).stdout.strip(), "",
                         "precondition: only HEAD reaches it")
        proc = h.gate_bypass()
        self.assertEqual(
            proc.returncode, 1,
            "a commit reachable from the checked-out detached HEAD is pushable "
            "and must stay outstanding\n" + self._out(proc))

    # --- 2. unreachable is not outstanding, but stays visible ---------------
    def test_unreachable_only_entry_exits_zero(self):
        h = self.harness()
        self._orphaned_bypass(h)
        proc = h.gate_bypass()
        self.assertEqual(
            proc.returncode, 0,
            "an entry reachable from no ref cannot be pushed and must not block "
            "every push forever (a7bf3cca)\n" + self._out(proc))

    def test_unreachable_only_entry_lets_pre_push_through(self):
        """End-to-end form of the defect: the push hook itself."""
        h = self.harness()
        self._orphaned_bypass(h)
        proc = h.pre_push()
        self.assertEqual(proc.returncode, 0, self._out(proc))

    def test_unreachable_entry_is_still_listed_in_human_output(self):
        h = self.harness()
        sha = self._orphaned_bypass(h)
        proc = h.gate_bypass()
        text = proc.stdout + proc.stderr
        self.assertIn(sha[:12], text, "must stay visible, not silently dropped\n" + self._out(proc))
        self.assertIn("unreachable", text.lower(), self._out(proc))

    def test_unreachable_entry_is_listed_separately_in_json(self):
        h = self.harness()
        sha = self._orphaned_bypass(h, subject="orphan-json")
        proc = h.gate_bypass("--json")
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["verdict"], "clean", self._out(proc))
        self.assertEqual(payload["entries"], [],
                         "outstanding `entries` must not hold the unreachable one")
        unreachable_keys = [k for k in payload if "unreachable" in k.lower()]
        self.assertEqual(len(unreachable_keys), 1,
                         "exactly one key naming the unreachable entries: %r" % payload)
        listed = payload[unreachable_keys[0]]
        self.assertIsInstance(listed, list)
        self.assertEqual([e["commit"] for e in listed], [sha])
        self.assertEqual(listed[0]["subject"], "orphan-json")

    def test_unreachable_entry_is_not_deleted_from_the_ledger(self):
        h = self.harness()
        sha = self._orphaned_bypass(h)
        before = h.ledger.read_bytes()
        h.gate_bypass()
        h.gate_bypass("--json")
        self.assertEqual(h.ledger.read_bytes(), before,
                         "gate-bypass.py is a reader; it must not rewrite the ledger")
        self.assertIn(sha, self._ledger_shas(h))

    # --- 3. undetermined is never clean -------------------------------------
    def test_missing_commit_object_is_unreachable_not_undetermined(self):
        """CONTRACT CHANGE (user ruling 2026-10-20, backlog 860c43db): this
        test used to assert a missing object is never clean (a7bf3cca). The
        ruling reclassified a full-length id whose object is definitively
        missing as unreachable: listed, never removed, not blocking. The
        abbreviated-id, malformed-id, blob and failing-git cases stay
        undetermined (MissingObjectLedgerEntries controls)."""
        h = self.harness()
        ghost = "0123456789abcdef0123456789abcdef01234567"
        self.assertNotEqual(h.git("cat-file", "-e", ghost, check=False).returncode, 0,
                            "anti-vacuity: the object must really be absent")
        h.ledger.write_text(ghost + "\tghost\n")
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 0, self._out(proc))
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 0, self._out(proc))
        payload = json.loads(proc.stdout)
        self.assertEqual([e["commit"] for e in payload["unreachable"]], [ghost], payload)
        self.assertEqual(payload["entries"], [], payload)

    def test_malformed_sha_is_not_clean(self):
        h = self.harness()
        for bad in ("not-a-sha", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", "--all", "HEAD~0x"):
            h.ledger.write_text(bad + "\tmalformed\n")
            proc = h.gate_bypass()
            self.assertIn(proc.returncode, (1, 2), "ledger sha %r\n%s" % (bad, self._out(proc)))

    def test_non_commit_object_is_not_clean(self):
        """A sha that exists but names a blob is not a commit whose
        reachability can be judged."""
        h = self.harness()
        blob = h.git("rev-parse", "HEAD:seed.txt").stdout.strip()
        self.assertEqual(h.git("cat-file", "-t", blob).stdout.strip(), "blob")
        h.ledger.write_text(blob + "\tblob\n")
        proc = h.gate_bypass()
        self.assertIn(proc.returncode, (1, 2), self._out(proc))

    def test_failing_git_reachability_check_is_not_clean(self):
        """Every git call except locating the ledger fails: reachability cannot
        be determined, so the (truly unreachable) entry must not read as clean."""
        h = self.harness()
        self._orphaned_bypass(h)
        real_git = _which("git")
        wrapper = h.root / ".stub-bin" / "git"
        wrapper.write_text(
            "#!/bin/sh\n"
            'case " $* " in\n'
            '  *" rev-parse "*"--git-common-dir"*) exec "%s" "$@" ;;\n'
            "esac\n"
            "echo 'injected git failure' >&2\n"
            "exit 128\n" % real_git
        )
        wrapper.chmod(0o755)
        proc = h.gate_bypass()
        self.assertIn(proc.returncode, (1, 2), self._out(proc))
        proc = h.gate_bypass("--json")
        self.assertIn(proc.returncode, (1, 2), self._out(proc))

    # --- 4. reachable again -> outstanding again -----------------------------
    def test_becoming_reachable_again_is_outstanding_again(self):
        h = self.harness()
        sha = self._orphaned_bypass(h)
        h.git("branch", "revived", sha)
        self.assertReachable(h, sha)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))
        self.assertIn(sha[:12], proc.stderr)

    # --- 5. mixed ledger -------------------------------------------------------
    def test_mixed_reachable_and_unreachable_exits_one(self):
        h = self.harness()
        orphan = self._orphaned_bypass(h)
        live = self._bypass_commit(h, "live.txt", "live-bypass")
        self.assertReachable(h, live)
        self.assertUnreachableButPresent(h, orphan)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 1, self._out(proc))
        self.assertEqual(json.loads(proc.stdout)["verdict"], "outstanding")

    def test_mixed_ledger_separates_the_two_in_json(self):
        h = self.harness()
        orphan = self._orphaned_bypass(h)
        live = self._bypass_commit(h, "live.txt", "live-bypass")
        payload = json.loads(h.gate_bypass("--json").stdout)
        self.assertEqual([e["commit"] for e in payload["entries"]], [live], payload)
        unreachable_keys = [k for k in payload if "unreachable" in k.lower()]
        self.assertEqual(len(unreachable_keys), 1, payload)
        self.assertEqual([e["commit"] for e in payload[unreachable_keys[0]]], [orphan])

    def test_mixed_ledger_lists_both_in_human_output(self):
        h = self.harness()
        orphan = self._orphaned_bypass(h)
        live = self._bypass_commit(h, "live.txt", "live-bypass")
        proc = h.gate_bypass()
        text = proc.stdout + proc.stderr
        self.assertIn(live[:12], text)
        self.assertIn(orphan[:12], text)
        self.assertIn("unreachable", text.lower(), self._out(proc))


# ---------------------------------------------------------------------------
# Ledger entries whose object is ABSENT from the object store.
#
# Observed 2026-10-20: `.git/gate-bypassed` held b77286119dc345a3cd5a1aa455db1942b6499087
# (a donegate fix later re-landed gated as 33a6c46b). The object had been
# pruned, so `git cat-file -t` failed and gate-bypass.py reported UNDETERMINED
# and blocked every push. No pre-commit run can clear it (it is an ancestor of
# no HEAD), so it blocked forever.
#
# User ruling 2026-10-20 (verbatim): 「ゲートを直す」 — a commit that has no
# content and cannot leave this machine is, for the purpose of "cannot be
# pushed", the same as an unreachable commit: report it as unreachable instead
# of blocking. This changes the a7bf3cca rule ("cannot be placed" =
# undetermined) for exactly one case.
#
# Contract (only "well-formed full-length id + object definitively missing"
# changes):
#   - full-length hex id, `git cat-file --batch-check` says "missing"
#       -> listed as unreachable, not outstanding; exit 0 if it is the only
#          entry; never removed from the ledger (neither by gate-bypass.py nor
#          by a green pre-commit)
#   - malformed id, an abbreviated id, an id naming a blob, a git call that
#     fails -> undetermined, exit 2                              [controls]
#   - a reachable ungated commit -> outstanding, exit 1          [control]
# ---------------------------------------------------------------------------
class MissingObjectLedgerEntries(GateTestCase):
    GHOST = "b77286119dc345a3cd5a1aa455db1942b6499087"

    def _out(self, proc):
        return "--- exit %d ---\n--- stdout ---\n%s\n--- stderr ---\n%s" % (
            proc.returncode, proc.stdout, proc.stderr)

    def _assert_missing(self, h, sha):
        """Anti-vacuity: the object really is absent (not merely unreachable)."""
        probe = h._run([_which("git"), "cat-file", "--batch-check"], stdin=sha + "\n")
        self.assertEqual(probe.returncode, 0, probe.stderr)
        self.assertEqual(probe.stdout.strip(), sha + " missing",
                         "anti-vacuity: %s must be absent from the object store" % sha)

    def _ghost_ledger(self, h, *extra_lines):
        self._assert_missing(h, self.GHOST)
        h.ledger.write_text("".join(
            [self.GHOST + "\tghost-subject\n"] + [ln + "\n" for ln in extra_lines]))

    def _bypass_commit(self, h, name, subject):
        h.write(name, subject + "\n")
        h.git("add", "-A")
        proc = h.commit(subject, "--no-verify")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return h.git("rev-parse", "HEAD").stdout.strip()

    # --- the changed case -----------------------------------------------------
    def test_missing_object_only_entry_exits_zero(self):
        h = self.harness()
        self._ghost_ledger(h)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 0, self._out(proc))
        text = proc.stdout + proc.stderr
        self.assertIn(self.GHOST[:12], text, "must stay visible\n" + self._out(proc))
        self.assertIn("unreachable", text.lower(), self._out(proc))

    def test_missing_object_is_listed_as_unreachable_in_json(self):
        h = self.harness()
        self._ghost_ledger(h)
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 0, self._out(proc))
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["verdict"], "clean", payload)
        self.assertEqual(payload["entries"], [], payload)
        self.assertEqual([e["commit"] for e in payload["unreachable"]], [self.GHOST])
        self.assertEqual(payload["unreachable"][0]["subject"], "ghost-subject")

    def test_missing_object_only_entry_lets_pre_push_through(self):
        h = self.harness()
        self._ghost_ledger(h)
        proc = h.pre_push()
        self.assertEqual(proc.returncode, 0, self._out(proc))

    def test_missing_object_entry_is_never_removed(self):
        h = self.harness()
        self._ghost_ledger(h)
        before = h.ledger.read_bytes()
        h.gate_bypass()
        h.gate_bypass("--json")
        self.assertEqual(h.ledger.read_bytes(), before,
                         "gate-bypass.py is a reader; it must not rewrite the ledger")
        # A green pre-commit over a non-empty staged diff clears only ancestors
        # of HEAD; a missing object is an ancestor of nothing, so it is kept.
        h.write("x.txt", "x\n")
        h.git("add", "x.txt")
        proc = h.pre_commit()
        self.assertEqual(proc.returncode, 0, self._out(proc))
        self.assertIn(self.GHOST, [ln.split("\t")[0] for ln in h.ledger_lines()],
                      "a missing-object entry must never be cleared")

    def test_missing_object_plus_reachable_ungated_exits_one(self):
        h = self.harness()
        live = self._bypass_commit(h, "live.txt", "live-bypass")
        lines = h.ledger_lines()
        self._ghost_ledger(h, *lines)
        proc = h.gate_bypass("--json")
        self.assertEqual(proc.returncode, 1, self._out(proc))
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["verdict"], "outstanding", payload)
        self.assertEqual([e["commit"] for e in payload["entries"]], [live], payload)
        self.assertEqual([e["commit"] for e in payload["unreachable"]], [self.GHOST])

    # --- restrictive controls (must stay GREEN before and after) ---------------
    def test_control_reachable_ungated_commit_is_outstanding(self):
        h = self.harness()
        self._bypass_commit(h, "a.txt", "on-main")
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 1, self._out(proc))

    def test_control_malformed_id_is_undetermined(self):
        h = self.harness()
        for bad in ("not-a-sha", "z" * 40, "--all", self.GHOST + "0", self.GHOST.upper()):
            h.ledger.write_text(bad + "\tmalformed\n")
            proc = h.gate_bypass()
            self.assertEqual(proc.returncode, 2, "ledger id %r\n%s" % (bad, self._out(proc)))

    def test_control_abbreviated_missing_id_is_undetermined(self):
        """An abbreviated id is not well-formed enough to say the object is
        definitively missing (it is a prefix lookup)."""
        h = self.harness()
        short = self.GHOST[:12]
        self._assert_missing(h, short)
        h.ledger.write_text(short + "\tshort\n")
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 2, self._out(proc))

    def test_control_blob_id_is_undetermined(self):
        h = self.harness()
        blob = h.git("rev-parse", "HEAD:seed.txt").stdout.strip()
        self.assertEqual(h.git("cat-file", "-t", blob).stdout.strip(), "blob")
        h.ledger.write_text(blob + "\tblob\n")
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 2, self._out(proc))

    def _failing_git(self, h, passthrough_case):
        real_git = _which("git")
        wrapper = h.root / ".stub-bin" / "git"
        wrapper.write_text(
            "#!/bin/sh\n"
            'case " $* " in\n'
            '  %s) exec "%s" "$@" ;;\n'
            "esac\n"
            "echo 'injected git failure' >&2\n"
            "exit 128\n" % (passthrough_case, real_git)
        )
        wrapper.chmod(0o755)

    def test_control_failing_git_is_undetermined(self):
        """Every git call except locating the ledger fails: "missing" cannot be
        told apart from a git error, so it must not read as unreachable."""
        h = self.harness()
        self._ghost_ledger(h)
        self._failing_git(h, '*" rev-parse "*"--git-common-dir"*')
        for args in ((), ("--json",)):
            proc = h.gate_bypass(*args)
            self.assertEqual(proc.returncode, 2, self._out(proc))

    def test_control_failing_object_lookup_is_undetermined(self):
        """Only the object lookup (cat-file) fails; everything else is real."""
        h = self.harness()
        self._ghost_ledger(h)
        wrapper = h.root / ".stub-bin" / "git"
        wrapper.write_text(
            "#!/bin/sh\n"
            'case " $* " in\n'
            '  *" cat-file "*) echo "injected cat-file failure" >&2; exit 128 ;;\n'
            "esac\n"
            'exec "%s" "$@"\n' % _which("git")
        )
        wrapper.chmod(0o755)
        proc = h.gate_bypass()
        self.assertEqual(proc.returncode, 2, self._out(proc))


# ---------------------------------------------------------------------------
# pre-push judges the commits THIS push carries, not every ledger entry
# (user ruling 2026-10-22 「ゲートを直す」: a841ad3c, an ungated commit living
# only on another session's branch, blocked `git push origin main` although
# the push did not carry it).
# ---------------------------------------------------------------------------
class PushRangeScoping(GateTestCase):
    def _out(self, proc):
        return "--- exit %d ---\n--- stdout ---\n%s\n--- stderr ---\n%s" % (
            proc.returncode, proc.stdout, proc.stderr)

    def test_only_ungated_commits_in_the_pushed_range_block(self):
        h = self.harness()
        remote = h.git("rev-parse", "HEAD").stdout.strip()  # what origin/main has

        # An ungated commit on a side branch the push does not carry.
        h.git("checkout", "-q", "-b", "side")
        h.write("side.txt", "side\n")
        h.git("add", "-A")
        self.assertEqual(h.commit("side-bypass", "--no-verify").returncode, 0)
        side = h.git("rev-parse", "HEAD").stdout.strip()
        h.git("checkout", "-q", "main")

        # A gated commit on main: the tip being pushed.
        h.write("main.txt", "gated\n")
        h.git("add", "-A")
        self.assertEqual(h.commit("gated-on-main").returncode, 0)
        tip = h.git("rev-parse", "HEAD").stdout.strip()

        self.assertIn(side, [ln.split("\t")[0] for ln in h.ledger_lines()],
                      "precondition: the side bypass is in the ledger")
        self.assertNotEqual(
            h.git("merge-base", "--is-ancestor", side, tip, check=False).returncode,
            0, "precondition: the side bypass is not in the pushed range")

        line = "refs/heads/main %s refs/heads/main %s\n" % (tip, remote)
        proc = h.pre_push(stdin=line)
        self.assertEqual(
            proc.returncode, 0,
            "an ungated commit the push does not carry must not block it\n"
            + self._out(proc))

        # Twin: an ungated commit that IS in the pushed range still blocks.
        h.write("main.txt", "ungated\n")
        h.git("add", "-A")
        self.assertEqual(h.commit("main-bypass", "--no-verify").returncode, 0)
        tip2 = h.git("rev-parse", "HEAD").stdout.strip()
        line2 = "refs/heads/main %s refs/heads/main %s\n" % (tip2, remote)
        proc = h.pre_push(stdin=line2)
        self.assertNotEqual(proc.returncode, 0,
                            "an ungated commit in the pushed range must block\n"
                            + self._out(proc))
        self.assertIn("main-bypass", proc.stderr)

        # Cannot determine the range (remote object unknown here): block.
        unknown = "f" * len(remote)
        line3 = "refs/heads/main %s refs/heads/main %s\n" % (tip2, unknown)
        proc = h.pre_push(stdin=line3)
        self.assertNotEqual(proc.returncode, 0,
                            "an undeterminable push range must block\n"
                            + self._out(proc))


if __name__ == "__main__":
    unittest.main(verbosity=2)
