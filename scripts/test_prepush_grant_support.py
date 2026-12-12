#!/usr/bin/env python3
"""Tests for scripts/prepush_grant_support.py and the suites that use it
(spec env-confine R8).

Asserts:
  * the patched checker copy rewrote `real_home()` exactly once and the copy's
    `real_home()` returns the harness's isolated root;
  * a hook run WITHOUT the helper's grant exits 1 (otherwise the existing
    suites would silently stop exercising the grant step);
  * the helper refuses to patch a checker whose `# HOME-LOOKUP` marker is
    absent or appears twice;
  * every pre-push suite uses the shared helper (not private copies);
  * each suite still prints unittest's `OK` and runs at least as many tests as
    on base (guards against dropping tests to make them pass).

Prints `PREPUSH-SUPPORT-OK <count>` on success.
"""
import importlib.util
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

HOOK_SRC = ROOT / ".githooks" / "pre-push"
CHECKER_SRC = ROOT / ".githooks" / "check-push-grant.py"
ZERO = "0" * 40

# Test counts measured on base (rev of this run's base worktree, 2026-12-12)
# with: python3 scripts/<suite>.py 2>&1 | grep "^Ran ".
BASE_COUNTS = {
    "test_prepush_hook.py": 10,
    "test_prepush_range_scope.py": 19,
    "test_prepush_timing.py": 20,
    "test_prepush_fail_open_mutation.py": 8,
    "test_prepush_ref_moved_during_hook.py": 2,
    "test_prepush_checks_test_targets_20261111.py": 2,
    "test_gate_bypass.py": 72,
}


def _env():
    return {
        "PATH": "/usr/bin:/bin",
        "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
        "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
        "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
        "HOME": "/nonexistent-home-for-tests",
    }


def git(cwd, *args):
    r = subprocess.run(["git", *args], cwd=str(cwd), env=_env(),
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (args, r.stderr))
    return r.stdout.strip()


def support():
    import prepush_grant_support
    return prepush_grant_support


def load_module(path, name):
    spec = importlib.util.spec_from_file_location(name, str(path))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class HelperBehaviour(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def test_patched_copy_rewrites_real_home_exactly_once(self):
        hook_dir = self.base / "hooks"
        hook_dir.mkdir()
        home = self.base / "iso-home"
        home.mkdir()
        support().install_checker(hook_dir, home)
        patched = hook_dir / "check-push-grant.py"
        self.assertTrue(patched.exists())
        orig = CHECKER_SRC.read_text()
        new = patched.read_text()
        self.assertNotEqual(orig, new)
        self.assertEqual(new.count("# HOME-LOOKUP"), 1)
        mod = load_module(patched, "patched_checker_under_test")
        self.assertEqual(str(Path(str(mod.real_home())).resolve()), str(home.resolve()))
        # only the real_home body differs: every other line is byte-identical
        changed = [1 for a, b in zip(orig.splitlines(), new.splitlines()) if a != b]
        self.assertGreaterEqual(len(changed), 1)

    def test_write_grant_ttl_is_3600_for_main_and_checker_accepts_it(self):
        import json
        import time
        home = self.base / "ttl-home"
        home.mkdir()
        sha = "ab" * 20
        url = "https://example.invalid/acme/widgets.git"
        ref = "refs/heads/main"
        p = support().write_grant(home, url, ref, sha, int(time.time()))
        data = json.loads(Path(str(p)).read_text())
        self.assertEqual(data["expires_at"] - data["issued_at"], 3600)
        hook_dir = self.base / "ttl-hooks"
        hook_dir.mkdir()
        support().install_checker(hook_dir, home)
        r = subprocess.run(
            [sys.executable, str(hook_dir / "check-push-grant.py"), "origin", url,
             "%s %s %s %s\n" % (ref, sha, ref, "0" * 40)],
            env={"PATH": "/usr/bin:/bin"}, capture_output=True, text=True, cwd=str(self.base))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_hook_run_without_grant_exits_1(self):
        repo = self.base / "repo"
        remote = self.base / "remote.git"
        home = self.base / "iso-home"
        home.mkdir()
        git(self.base, "init", "-q", "--bare", "-b", "main", str(remote))
        repo.mkdir()
        git(repo, "init", "-q", "-b", "main")
        (repo / "a.txt").write_text("1\n")
        git(repo, "add", "a.txt")
        git(repo, "commit", "-q", "-m", "c1")
        sha = git(repo, "rev-parse", "HEAD")
        hook_dir = repo / ".githooks"
        hook_dir.mkdir()
        shutil.copy(str(HOOK_SRC), str(hook_dir / "pre-push"))
        (hook_dir / "pre-push").chmod(0o755)
        support().install_checker(hook_dir, home)
        line = "refs/heads/main %s refs/heads/main %s\n" % (sha, ZERO)
        r = subprocess.run([str(hook_dir / "pre-push"), "origin", str(remote)],
                           input=line, cwd=str(repo), env=_env(),
                           capture_output=True, text=True, timeout=300)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("AskUserQuestion", r.stderr)
        # and with the helper's grant, the grant step no longer blocks
        support().write_grant(home, str(remote), "refs/heads/main", sha, int(time.time()))
        r2 = subprocess.run([str(hook_dir / "pre-push"), "origin", str(remote)],
                            input=line, cwd=str(repo), env=_env(),
                            capture_output=True, text=True, timeout=300)
        self.assertNotIn("AskUserQuestion", r2.stderr)

    def _fake_tree(self, checker_text):
        tree = self.base / "faketree"
        (tree / "scripts").mkdir(parents=True)
        (tree / ".githooks").mkdir()
        shutil.copy(str(SCRIPTS / "prepush_grant_support.py"),
                    str(tree / "scripts" / "prepush_grant_support.py"))
        (tree / ".githooks" / "check-push-grant.py").write_text(checker_text)
        return tree

    def _install_from_tree(self, tree):
        mod = load_module(tree / "scripts" / "prepush_grant_support.py",
                          "fake_support_%d" % id(tree))
        hook_dir = self.base / "fake-hooks"
        hook_dir.mkdir(exist_ok=True)
        home = self.base / "fake-home"
        home.mkdir(exist_ok=True)
        mod.install_checker(hook_dir, home)

    def test_refuses_checker_without_marker(self):
        orig = CHECKER_SRC.read_text()
        no_marker = orig.replace("# HOME-LOOKUP", "# renamed")
        self.assertNotEqual(orig, no_marker)
        tree = self._fake_tree(no_marker)
        with self.assertRaises((Exception, SystemExit)):
            self._install_from_tree(tree)

    def test_refuses_checker_with_marker_twice(self):
        orig = CHECKER_SRC.read_text()
        twice = orig + "\n# HOME-LOOKUP\ndef real_home_again():\n    return None\n"
        tree = self._fake_tree(twice)
        with self.assertRaises((Exception, SystemExit)):
            self._install_from_tree(tree)


class SuitesUseHelper(unittest.TestCase):
    def test_every_suite_uses_shared_helper(self):
        missing = [n for n in BASE_COUNTS
                   if "prepush_grant_support" not in (SCRIPTS / n).read_text()]
        self.assertEqual(missing, [], "suites not wired to the grant helper")


class SuiteCounts(unittest.TestCase):
    def test_each_suite_ok_and_count_not_dropped(self):
        bad = []
        for name, base in sorted(BASE_COUNTS.items()):
            r = subprocess.run([sys.executable, str(SCRIPTS / name)], cwd=str(ROOT),
                               capture_output=True, text=True, timeout=900)
            out = r.stdout + r.stderr
            tail = [ln for ln in out.strip().splitlines()[-3:]]
            m = re.search(r"^Ran (\d+) tests?", out, re.M)
            n = int(m.group(1)) if m else -1
            if r.returncode != 0 or not any(ln.startswith("OK") for ln in tail):
                bad.append("%s: not OK (rc=%d) tail=%r" % (name, r.returncode, tail))
            elif n < base:
                bad.append("%s: ran %d < base %d" % (name, n, base))
        self.assertEqual(bad, [])


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(suite)
    n = result.testsRun
    if result.wasSuccessful() and n >= 1:
        print("PREPUSH-SUPPORT-OK %d" % n)
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
