#!/usr/bin/env python3
"""Black-box tests for scripts/nightly_full_suite.py, written from
docs/specs/nightly-full-suite.md only (independent of the implementation).

Never runs a real cargo: `--cargo` is a fake python script that returns canned output / exit codes
per crate. Temp git repo + temp state dir + temp worktree + temp HOME / XDG_STATE_HOME; every
subprocess is bounded by a timeout. Detached `kick` launches are awaited by bounded polling.

Run: python3 scripts/test_nightly_full_suite.py
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "nightly_full_suite.py"

CLEAN_OUT = """\
     Running unittests src/lib.rs (target/debug/deps/{n}-abc)

running 2 tests
test a ... ok
test b ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

   Doc-tests {n}

running 3 tests
test c ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
"""

FAILED_OUT = """\
     Running unittests src/lib.rs (target/debug/deps/{n}-abc)

running 2 tests
test unit_bad ... FAILED
test unit_ok ... ok

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out

     Running tests/foo.rs (target/debug/deps/foo-123)

running 2 tests
test bar ... FAILED
test baz ... ok

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out

   Doc-tests {n}

running 1 test
test src/lib.rs - thing (line 3) ... FAILED

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
"""

BUILD_ERR_OUT = "error[E0432]: unresolved import `nope`\nerror: could not compile `{n}`\n"
NO_RESULT_OUT = "running 0 tests\n"
EXIT0_BUT_FAILED_OUT = (
    "     Running unittests src/lib.rs (target/debug/deps/x)\n"
    "test weird ... FAILED\n"
    "test result: ok. 1 passed; 0 failed; 0 ignored\n"
)

FAKE_CARGO = r'''#!/usr/bin/env python3
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
with open(os.path.join(here, "calls.jsonl"), "a") as f:
    f.write(json.dumps({"args": args, "cwd": os.getcwd(),
                        "color": os.environ.get("CARGO_TERM_COLOR")}) + "\n")
cfg = json.load(open(os.path.join(here, "cfg.json")))
name = args[args.index("-p") + 1] if "-p" in args else None
c = cfg.get(name, {"out": "", "exit": 0})
sys.stdout.write(c["out"])
sys.stdout.flush()
if c.get("err"):
    sys.stderr.write(c["err"])
sys.exit(c["exit"])
'''


def git(cwd, *args):
    return subprocess.run(("git", *args), cwd=cwd, check=True, capture_output=True,
                          text=True, timeout=60).stdout.strip()


class Fixture:
    def __init__(self, crate_cfg=None):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(os.path.realpath(self.tmp.name))
        self.base = base
        self.home = base / "home"
        self.home.mkdir()
        self.xdg = base / "xdg"
        self.xdg.mkdir()
        self.repo = base / "repo"
        self.state = base / "state"
        self.wt = base / "wt"
        self.fake_dir = base / "fake"
        self.fake_dir.mkdir()
        self.cargo = self.fake_dir / "cargo"
        self.cargo.write_text(FAKE_CARGO)
        self.cargo.chmod(0o755)
        self.set_cfg(crate_cfg or {})
        self._make_repo()
        self.procs = []

    def set_cfg(self, cfg):
        (self.fake_dir / "cfg.json").write_text(json.dumps(cfg))

    def calls(self):
        p = self.fake_dir / "calls.jsonl"
        if not p.exists():
            return []
        return [json.loads(l) for l in p.read_text().splitlines() if l.strip()]

    def _make_repo(self):
        r = self.repo
        r.mkdir()
        git(r, "init", "-q", "-b", "main")
        git(r, "config", "user.email", "t@t.t")
        git(r, "config", "user.name", "t")
        (r / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/*"]\nresolver = "2"\n')
        for n in ("zeta", "alpha", "mid"):
            d = r / "crates" / n
            d.mkdir(parents=True)
            (d / "Cargo.toml").write_text(f'[package]\nname = "{n}"\nversion = "0.1.0"\n')
        (r / "crates" / "notacrate").mkdir()
        (r / "crates" / "notacrate" / "README.txt").write_text("not a crate\n")
        git(r, "add", "-A")
        git(r, "commit", "-q", "-m", "init")

    def commit_more(self, name="extra.txt"):
        (self.repo / name).write_text("x\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "more " + name)
        return git(self.repo, "rev-parse", "HEAD")

    def head(self):
        return git(self.repo, "rev-parse", "HEAD")

    def env(self):
        e = dict(os.environ)
        e["HOME"] = str(self.home)
        e["XDG_STATE_HOME"] = str(self.xdg)
        return e

    def common(self, cargo=None, crates=None, ref=None):
        a = ["--repo", str(self.repo), "--state-dir", str(self.state),
             "--worktree", str(self.wt), "--cargo", str(cargo or self.cargo)]
        if crates:
            a += ["--crates", crates]
        if ref:
            a += ["--ref", ref]
        return a

    def script(self, *args, timeout=120):
        return subprocess.run([sys.executable, str(SCRIPT), *args], env=self.env(),
                              capture_output=True, text=True, timeout=timeout)

    def run(self, **kw):
        return self.script("run", *self.common(**kw))

    def latest(self):
        return json.loads((self.state / "latest.json").read_text())

    def write_latest(self, obj):
        self.state.mkdir(parents=True, exist_ok=True)
        (self.state / "latest.json").write_text(obj if isinstance(obj, str) else json.dumps(obj))

    def spawn_sleeper(self):
        p = subprocess.Popen(["sleep", "120"])
        self.procs.append(p)
        return p

    def dead_pid(self):
        p = subprocess.Popen(["true"])
        p.wait(timeout=30)
        return p.pid

    def put_lock(self, pid):
        lock = self.state / "run.lock"
        lock.mkdir(parents=True, exist_ok=True)
        (lock / "pid").write_text(str(pid))
        return lock

    def cleanup(self):
        for p in self.procs:
            p.kill()
            p.wait(timeout=30)
        self.tmp.cleanup()


def cfg_all(kind="clean", names=("alpha", "mid", "zeta")):
    table = {
        "clean": {"out": CLEAN_OUT, "exit": 0},
        "failed": {"out": FAILED_OUT, "exit": 101},
    }
    out = {}
    for n in names:
        c = dict(table[kind])
        c["out"] = c["out"].format(n=n)
        out[n] = c
    return out


class Base(unittest.TestCase):
    def mk(self, cfg=None):
        fx = Fixture(cfg)
        self.addCleanup(fx.cleanup)
        return fx


class RunTests(Base):
    def test_all_clean(self):
        fx = self.mk(cfg_all("clean"))
        r = fx.run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "clean")
        self.assertEqual(res["rev"], fx.head())
        self.assertEqual(sorted(res["crates"]), ["alpha", "mid", "zeta"])
        total = 0
        for name, c in res["crates"].items():
            self.assertEqual(c["outcome"], "clean")
            self.assertEqual(c["exit"], 0)
            self.assertEqual(c["failed"], 0)
            self.assertEqual(c["failed_tests"], [])
            self.assertTrue(Path(c["log"]).is_file(), c["log"])
            total += c["passed"]
        self.assertEqual(total, 15)  # 5 per crate
        run_dir = fx.state / "runs" / res["run_id"]
        self.assertRegex(res["run_id"], r"^\d{8}T\d{6}Z$")
        self.assertEqual(json.loads((run_dir / "result.json").read_text()), res)

    def test_members_expanded_sorted_excluding_non_crates(self):
        fx = self.mk(cfg_all("clean"))
        fx.run()
        pkgs = [c["args"][c["args"].index("-p") + 1] for c in fx.calls()]
        self.assertEqual(pkgs, ["alpha", "mid", "zeta"])
        for c in fx.calls():
            self.assertEqual(c["args"][0], "test")
            self.assertIn("--no-fail-fast", c["args"])

    def test_crates_option_limits(self):
        fx = self.mk(cfg_all("clean"))
        r = fx.run(crates="mid")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(list(fx.latest()["crates"]), ["mid"])
        self.assertEqual(len(fx.calls()), 1)

    def test_color_never_and_cwd_is_worktree(self):
        fx = self.mk(cfg_all("clean"))
        fx.run(crates="alpha")
        calls = fx.calls()
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0]["color"], "never")
        self.assertEqual(os.path.realpath(calls[0]["cwd"]), str(fx.wt))

    def test_failed_tests_parsed_with_targets(self):
        fx = self.mk(cfg_all("failed"))
        r = fx.run(crates="alpha")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "failed")
        c = res["crates"]["alpha"]
        self.assertEqual(c["outcome"], "failed")
        self.assertEqual(c["exit"], 101)
        self.assertEqual(c["passed"], 2)
        self.assertEqual(c["failed"], 3)
        got = {(t["target"], t["test"]) for t in c["failed_tests"]}
        self.assertEqual(got, {
            ("unittests src/lib.rs", "unit_bad"),
            ("tests/foo.rs", "bar"),
            ("doc-tests alpha", "src/lib.rs - thing (line 3)"),
        })

    def test_stderr_is_captured_in_log_and_parsed(self):
        fx = self.mk({"alpha": {"out": "", "err": FAILED_OUT.format(n="alpha"), "exit": 101}})
        fx.run(crates="alpha")
        c = fx.latest()["crates"]["alpha"]
        self.assertEqual(c["outcome"], "failed")
        self.assertIn("unit_bad", Path(c["log"]).read_text())

    def test_nonzero_without_failed_line_is_undetermined(self):
        fx = self.mk({"alpha": {"out": BUILD_ERR_OUT.format(n="alpha"), "exit": 101}})
        r = fx.run(crates="alpha")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "undetermined")
        c = res["crates"]["alpha"]
        self.assertEqual(c["outcome"], "undetermined")
        self.assertTrue(c.get("reason"))

    def test_undetermined_beats_failed(self):
        cfg = cfg_all("failed", names=("alpha",))
        cfg["mid"] = {"out": BUILD_ERR_OUT.format(n="mid"), "exit": 101}
        cfg["zeta"] = cfg_all("clean", names=("zeta",))["zeta"]
        fx = self.mk(cfg)
        r = fx.run()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "undetermined")
        self.assertEqual(res["crates"]["alpha"]["outcome"], "failed")
        self.assertEqual(res["crates"]["mid"]["outcome"], "undetermined")
        self.assertEqual(res["crates"]["zeta"]["outcome"], "clean")

    def test_exit0_without_result_line_is_undetermined(self):
        fx = self.mk({"alpha": {"out": NO_RESULT_OUT, "exit": 0}})
        r = fx.run(crates="alpha")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertEqual(fx.latest()["crates"]["alpha"]["outcome"], "undetermined")
        self.assertEqual(fx.latest()["outcome"], "undetermined")

    def test_exit0_with_failed_line_is_undetermined(self):
        fx = self.mk({"alpha": {"out": EXIT0_BUT_FAILED_OUT, "exit": 0}})
        r = fx.run(crates="alpha")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertEqual(fx.latest()["crates"]["alpha"]["outcome"], "undetermined")

    def test_missing_cargo_executable_is_undetermined(self):
        fx = self.mk(cfg_all("clean"))
        r = fx.run(cargo=fx.base / "no-such-cargo", crates="alpha")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "undetermined")
        self.assertNotEqual(res["crates"]["alpha"]["outcome"], "clean")

    def test_unresolvable_ref_is_undetermined_with_reason(self):
        fx = self.mk(cfg_all("clean"))
        r = fx.run(ref="no-such-ref")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "undetermined")
        self.assertTrue(res.get("reason"))
        self.assertEqual(res["crates"], {})
        self.assertEqual(fx.calls(), [])

    def test_dirty_worktree_is_undetermined(self):
        fx = self.mk(cfg_all("clean"))
        self.assertEqual(fx.run().returncode, 0)
        (fx.wt / "untracked.txt").write_text("dirt\n")
        fx.state.joinpath("latest.json").unlink()
        n = len(fx.calls())
        r = fx.run()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        res = fx.latest()
        self.assertEqual(res["outcome"], "undetermined")
        self.assertIn("dirty", res.get("reason", ""))
        self.assertEqual(res["crates"], {})
        self.assertEqual(len(fx.calls()), n)

    def test_second_run_checks_out_new_rev(self):
        fx = self.mk(cfg_all("clean"))
        self.assertEqual(fx.run().returncode, 0)
        first = fx.latest()["rev"]
        new = fx.commit_more()
        self.assertNotEqual(first, new)
        r = fx.run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(fx.latest()["rev"], new)
        self.assertEqual(git(fx.wt, "rev-parse", "HEAD"), new)
        self.assertTrue((fx.wt / "extra.txt").exists())

    def test_live_lock_exit3_and_latest_untouched(self):
        fx = self.mk(cfg_all("clean"))
        fx.write_latest({"schema": 1, "outcome": "clean", "rev": "a" * 40, "crates": {}})
        before = (fx.state / "latest.json").read_text()
        fx.put_lock(fx.spawn_sleeper().pid)
        r = fx.run()
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("already running", r.stderr)
        self.assertEqual((fx.state / "latest.json").read_text(), before)
        self.assertEqual(fx.calls(), [])

    def test_dead_lock_is_taken_over_and_released(self):
        fx = self.mk(cfg_all("clean"))
        lock = fx.put_lock(fx.dead_pid())
        r = fx.run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(fx.latest()["outcome"], "clean")
        self.assertFalse(lock.exists())

    def test_lock_released_after_normal_run(self):
        fx = self.mk(cfg_all("clean"))
        r = fx.run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(fx.latest()["outcome"], "clean")  # the run really happened
        self.assertFalse((fx.state / "run.lock").exists())


class KickTests(Base):
    def kick(self, fx, *extra, timeout=120):
        return fx.script("kick", *fx.common(), *extra, timeout=timeout)

    def test_no_latest_no_launch(self):
        fx = self.mk(cfg_all("clean"))
        r = self.kick(fx, "--no-launch")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("nightly: no completed run yet", r.stdout)
        time.sleep(2)
        self.assertFalse((fx.state / "latest.json").exists())
        self.assertEqual(fx.calls(), [])

    def test_unreadable_json(self):
        fx = self.mk(cfg_all("clean"))
        fx.write_latest("{not json")
        r = self.kick(fx, "--no-launch")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("unreadable", r.stdout)

    def test_invalid_outcome_value(self):
        fx = self.mk(cfg_all("clean"))
        fx.write_latest({"schema": 1, "outcome": "great", "rev": "a" * 40, "crates": {}})
        r = self.kick(fx, "--no-launch")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("unreadable", r.stdout)

    def test_clean_report(self):
        fx = self.mk(cfg_all("clean"))
        rev = "0123456789abcdef" * 2 + "01234567"
        fx.write_latest({"schema": 1, "outcome": "clean", "rev": rev, "crates": {}})
        r = self.kick(fx, "--no-launch")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("clean @" + rev[:12], r.stdout)

    def test_failed_report(self):
        fx = self.mk(cfg_all("clean"))
        rev = "fedcba9876543210" * 2 + "fedcba98"
        fx.write_latest({"schema": 1, "outcome": "failed", "rev": rev, "crates": {
            "alpha": {"outcome": "failed", "failed": 2, "passed": 1,
                      "failed_tests": [{"target": "t", "test": "x"}]}}})
        r = self.kick(fx, "--no-launch")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED", r.stdout)
        self.assertIn(rev[:12], r.stdout)

    def test_undetermined_report(self):
        fx = self.mk(cfg_all("clean"))
        rev = "abcdef0123456789" * 2 + "abcdef01"
        fx.write_latest({"schema": 1, "outcome": "undetermined", "rev": rev,
                         "reason": "x", "crates": {}})
        r = self.kick(fx, "--no-launch")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("UNDETERMINED", r.stdout)
        self.assertIn(rev[:12], r.stdout)

    def test_kick_launches_detached_run(self):
        fx = self.mk(cfg_all("clean"))
        r = self.kick(fx, timeout=60)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)  # no prior result
        deadline = time.time() + 30
        while time.time() < deadline and not (fx.state / "latest.json").exists():
            time.sleep(0.3)
        self.assertTrue((fx.state / "latest.json").exists(), "detached run never wrote latest.json")
        self.assertEqual(fx.latest()["outcome"], "clean")
        while time.time() < deadline and (fx.state / "run.lock").exists():
            time.sleep(0.3)
        self.assertFalse((fx.state / "run.lock").exists())

    def test_live_lock_reports_in_progress_and_does_not_launch(self):
        fx = self.mk(cfg_all("clean"))
        rev = "0123456789abcdef" * 2 + "01234567"
        fx.write_latest({"schema": 1, "outcome": "clean", "rev": rev, "crates": {}})
        before = (fx.state / "latest.json").read_text()
        fx.put_lock(fx.spawn_sleeper().pid)
        r = self.kick(fx)
        self.assertIn("already in progress", r.stdout)
        time.sleep(3)
        self.assertEqual(fx.calls(), [])
        self.assertEqual((fx.state / "latest.json").read_text(), before)


class FailuresTests(Base):
    RESULT = {
        "schema": 1, "outcome": "failed", "rev": "a" * 40,
        "crates": {
            "alpha": {"outcome": "failed", "failed_tests": [
                {"target": "tests/foo.rs", "test": "bar"},
                {"target": "unittests src/lib.rs", "test": "baz"}]},
            "mid": {"outcome": "failed", "failed_tests": [
                {"target": "doc-tests mid", "test": "doc1"}]},
            "zeta": {"outcome": "clean", "failed_tests": []},
        },
    }

    def failures(self, fx, *extra):
        return fx.script("failures", "--state-dir", str(fx.state), *extra)

    def test_lines_format(self):
        fx = self.mk()
        fx.write_latest(self.RESULT)
        r = self.failures(fx)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        lines = set(r.stdout.splitlines())
        self.assertEqual(lines, {
            "alpha\ttests/foo.rs\tbar",
            "alpha\tunittests src/lib.rs\tbaz",
            "mid\tdoc-tests mid\tdoc1",
        })

    def test_crate_filter(self):
        fx = self.mk()
        fx.write_latest(self.RESULT)
        r = self.failures(fx, "--crate", "mid")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["mid\tdoc-tests mid\tdoc1"])

    def test_json_array(self):
        fx = self.mk()
        fx.write_latest(self.RESULT)
        r = self.failures(fx, "--json")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        data = json.loads(r.stdout)
        self.assertIsInstance(data, list)
        self.assertEqual(len(data), 3)
        flat = json.dumps(data)
        for s in ("alpha", "tests/foo.rs", "bar", "doc-tests mid", "doc1"):
            self.assertIn(s, flat)

    def test_no_latest_exit2(self):
        fx = self.mk()
        r = self.failures(fx)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertTrue(r.stderr.strip())
        self.assertNotIn("can't open file", r.stderr)  # not just the interpreter failing

    def test_undetermined_exit2_but_prints_readable_failures(self):
        fx = self.mk()
        res = json.loads(json.dumps(self.RESULT))
        res["outcome"] = "undetermined"
        fx.write_latest(res)
        r = self.failures(fx)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("alpha\ttests/foo.rs\tbar", r.stdout)
        self.assertTrue(r.stderr.strip())

    def test_clean_exit0_empty(self):
        fx = self.mk()
        fx.write_latest({"schema": 1, "outcome": "clean", "rev": "a" * 40,
                         "crates": {"zeta": {"outcome": "clean", "failed_tests": []}}})
        r = self.failures(fx)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.strip(), "")


if __name__ == "__main__":
    unittest.main()
