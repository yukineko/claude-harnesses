#!/usr/bin/env python3
"""Wiring tests for the grant step in .githooks/pre-push (spec env-confine R3).

The hook is run as a subprocess from a temp git repo with a bare remote. The
checker is installed ONLY through scripts/prepush_grant_support.py
`install_checker(hook_dir, home)` (the patched test-time copy, R8) for the
empty-home and valid-grant cases, so these tests never read or write the real
account home (`<pw_dir>/.fde`).

Prints `PREPUSH-WIRING-OK <count>` and exits 0 only if all passed, count >= 1.
"""
import ast
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

HOOK_SRC = ROOT / ".githooks" / "pre-push"
CHECKER_SRC = ROOT / ".githooks" / "check-push-grant.py"
FIXTURE = ROOT / "scripts" / "fixtures" / "prepush_uptodate_stdin.txt"
ZERO = "0" * 40
MAIN = "refs/heads/main"


def _env(extra_path=None):
    path = "/usr/bin:/bin"
    if extra_path:
        path = extra_path + ":" + path
    return {
        "PATH": path,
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
    import prepush_grant_support  # the R8 helper; absent on base -> ImportError
    return prepush_grant_support


class Harness:
    """Temp repo + bare remote + hook copy + an isolated (patched) home."""

    def __init__(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.remote = base / "remote.git"
        self.repo = base / "repo"
        self.home = base / "home"
        self.home.mkdir()
        git(base, "init", "-q", "--bare", "-b", "main", str(self.remote))
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main")
        git(self.repo, "remote", "add", "origin", str(self.remote))
        (self.repo / "a.txt").write_text("1\n")
        git(self.repo, "add", "a.txt")
        git(self.repo, "commit", "-q", "-m", "c1")
        self.hook_dir = self.repo / ".githooks"
        self.hook_dir.mkdir()
        self.hook = self.hook_dir / "pre-push"
        shutil.copy(str(HOOK_SRC), str(self.hook))
        self.hook.chmod(0o755)
        self.url = str(self.remote)
        self.sha = git(self.repo, "rev-parse", "HEAD")

    def close(self):
        self.tmp.cleanup()

    def stdin_main(self, sha=None, remote_sha=ZERO):
        return "%s %s %s %s\n" % (MAIN, sha or self.sha, MAIN, remote_sha)

    def run_hook(self, stdin_text, cwd=None, hook=None, env=None):
        return subprocess.run(
            [str(hook or self.hook), "origin", self.url],
            input=stdin_text, cwd=str(cwd or self.repo),
            env=env or _env(), capture_output=True, text=True, timeout=300)


class WiringBase(unittest.TestCase):
    def setUp(self):
        self.h = Harness()

    def tearDown(self):
        self.h.close()

    def assert_grant_block(self, r, ref=MAIN):
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(ref, r.stderr)
        self.assertIn("AskUserQuestion", r.stderr)
        self.assertIn("push を許可する", r.stderr)


class GrantStep(WiringBase):
    def test_empty_home_blocks_with_grant_message(self):
        support().install_checker(self.h.hook_dir, self.h.home)
        r = self.h.run_hook(self.h.stdin_main())
        self.assert_grant_block(r)
        self.assertIn("[push-grant", r.stderr)

    def test_valid_grant_passes_grant_step(self):
        s = support()
        s.install_checker(self.h.hook_dir, self.h.home)
        s.write_grant(self.h.home, self.h.url, MAIN, self.h.sha, int(time.time()))
        r = self.h.run_hook(self.h.stdin_main())
        self.assertNotIn("AskUserQuestion", r.stderr)
        self.assertNotIn("no ref lines", r.stderr)

    def test_checker_file_deleted_blocks(self):
        s = support()
        s.install_checker(self.h.hook_dir, self.h.home)
        s.write_grant(self.h.home, self.h.url, MAIN, self.h.sha, int(time.time()))
        os.remove(str(self.h.hook_dir / "check-push-grant.py"))
        r = self.h.run_hook(self.h.stdin_main())
        self.assertEqual(r.returncode, 1, r.stderr)

    def test_empty_stdin_blocks_with_no_ref_lines(self):
        support().install_checker(self.h.hook_dir, self.h.home)
        r = self.h.run_hook("")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("no ref lines", r.stderr)

    def test_grant_for_other_sha_blocks(self):
        s = support()
        s.install_checker(self.h.hook_dir, self.h.home)
        s.write_grant(self.h.home, self.h.url, MAIN, "ab" * 20, int(time.time()))
        self.assert_grant_block(self.h.run_hook(self.h.stdin_main()))


class PythonCompat(unittest.TestCase):
    def test_checker_parses_as_python_39(self):
        src = CHECKER_SRC.read_text()
        ast.parse(src, feature_version=(3, 9))

    def test_checker_compiles_under_usr_bin_python3(self):
        self.assertTrue(CHECKER_SRC.exists(), "checker missing")
        py = "/usr/bin/python3"
        if not os.path.exists(py):
            self.skipTest("no /usr/bin/python3")
        ver = subprocess.run([py, "--version"], capture_output=True, text=True)
        sys.stderr.write("saw %s%s\n" % (ver.stdout.strip(), ver.stderr.strip()))
        with tempfile.TemporaryDirectory() as d:
            out = os.path.join(d, "x.pyc")
            import py_compile  # noqa: F401
            r = subprocess.run(
                [py, "-c",
                 "import py_compile,sys; py_compile.compile(sys.argv[1], cfile=sys.argv[2], doraise=True)",
                 str(CHECKER_SRC), out],
                capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


class F2NotFromCheckout(WiringBase):
    def test_worktree_shadow_checker_is_not_used(self):
        h = self.h
        support().install_checker(h.hook_dir, h.home)
        (h.repo / "scripts").mkdir()
        (h.repo / "scripts" / "check-push-grant.py").write_text("import sys\nsys.exit(0)\n")
        git(h.repo, "add", "scripts")
        git(h.repo, "commit", "-q", "-m", "shadow")
        wt = Path(h.tmp.name) / "wt"
        git(h.repo, "worktree", "add", "-q", "-b", "wtb", str(wt))
        (wt / "scripts").mkdir(exist_ok=True)
        (wt / "scripts" / "check-push-grant.py").write_text("exit 0\n")
        sha = git(wt, "rev-parse", "HEAD")
        r = h.run_hook(h.stdin_main(sha=sha), cwd=wt)
        self.assert_grant_block(r)

    def test_hook_text_never_names_scripts_copy(self):
        self.assertNotIn("scripts/check-push-grant.py", HOOK_SRC.read_text())


class F8NotConsumed(WiringBase):
    def _lines(self):
        return HOOK_SRC.read_text().splitlines()

    def test_grant_step_line_position_and_uses_variable(self):
        lines = self._lines()
        cat = [i for i, ln in enumerate(lines) if ln.strip() == 'PUSH_INPUT="$(cat)"']
        self.assertEqual(len(cat), 1)
        steps = [i for i, ln in enumerate(lines) if "check-push-grant.py" in ln
                 and not ln.lstrip().startswith("#")]
        self.assertEqual(len(steps), 1, "exactly one grant-step line expected")
        step = steps[0]
        self.assertGreater(step, cat[0])
        self.assertIn('"$PUSH_INPUT"', lines[step])
        self.assertNotIn("$(cat)", lines[step])
        for i, ln in enumerate(lines[cat[0]:], start=cat[0]):
            if ln.lstrip().startswith("#"):
                continue
            if "cargo" in ln or "specguard" in ln:
                self.assertLess(step, i, "grant step must precede first cargo/specguard code token")
                break

    def test_later_phase_still_receives_ref_lines(self):
        # Observable: the bypass-ledger phase (stub that fails and echoes its
        # arguments) blocks naming the pushed sha, which only happens if the
        # later phases still read the ref lines from $PUSH_INPUT.
        h = self.h
        s = support()
        s.install_checker(h.hook_dir, h.home)
        s.write_grant(h.home, h.url, MAIN, h.sha, int(time.time()))
        (h.repo / "scripts").mkdir()
        (h.repo / "scripts" / "gate-bypass.py").write_text(
            "import sys\nsys.stderr.write('LEDGER-STUB-BLOCK ' + ' '.join(sys.argv[1:]) + '\\n')\nsys.exit(1)\n")
        git(h.repo, "add", "scripts")
        git(h.repo, "commit", "-q", "-m", "ungated stub")
        sha = git(h.repo, "rev-parse", "HEAD")
        s.write_grant(h.home, h.url, MAIN, sha, int(time.time()))
        r = h.run_hook(h.stdin_main(sha=sha))
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertNotIn("AskUserQuestion", r.stderr)
        self.assertIn("LEDGER-STUB-BLOCK", r.stderr)
        self.assertIn(sha, r.stderr)

    def test_header_no_longer_says_first_of_the_six(self):
        self.assertNotIn("FIRST of the six", HOOK_SRC.read_text())

    def _header(self):
        out = []
        for ln in HOOK_SRC.read_text().splitlines():
            if not ln.startswith("#"):
                break
            out.append(ln)
        return " ".join(x.lstrip("# ").strip() for x in out).lower()

    def test_header_says_seven_blocking_checks_not_six(self):
        text = " ".join(self._header().split())
        self.assertIn("seven blocking checks", text)
        self.assertNotIn("six blocking checks", text)

    def test_no_remaining_six_blocking_checks_anywhere_in_comments(self):
        for ln in HOOK_SRC.read_text().splitlines():
            if ln.lstrip().startswith("#"):
                self.assertNotIn("the six blocking checks", ln.lower())


class TagPushNotGated(WiringBase):
    def test_tag_push_with_empty_home_passes_grant_step(self):
        support().install_checker(self.h.hook_dir, self.h.home)
        line = "refs/tags/v1 %s refs/tags/v1 %s\n" % (self.h.sha, ZERO)
        r = self.h.run_hook(line)
        self.assertNotIn("AskUserQuestion", r.stderr)
        self.assertNotIn("[push-grant", r.stderr)
        self.assertNotIn("push を許可する", r.stderr)


class Round2F1(WiringBase):
    def test_fake_python3_first_on_path_does_not_pass(self):
        h = self.h
        support().install_checker(h.hook_dir, h.home)
        fake = Path(h.tmp.name) / "fakebin"
        fake.mkdir()
        (fake / "python3").write_text("#!/bin/sh\nexit 0\n")
        (fake / "python3").chmod(0o755)
        r = h.run_hook(h.stdin_main(), env=_env(extra_path=str(fake)))
        self.assert_grant_block(r)

    def test_hook_text_has_no_grant_dir(self):
        self.assertNotIn("--grant-dir", HOOK_SRC.read_text())

    def test_grant_step_uses_absolute_env_and_python(self):
        lines = [ln for ln in HOOK_SRC.read_text().splitlines()
                 if "check-push-grant.py" in ln and not ln.lstrip().startswith("#")]
        self.assertEqual(len(lines), 1)
        ln = lines[0]
        self.assertIn("/usr/bin/env", ln)
        self.assertIn("/usr/bin/python3", ln)
        self.assertNotIn("python3 ", ln.replace("/usr/bin/python3 ", ""))


class Round2F9Observation(unittest.TestCase):
    def test_up_to_date_push_observation_written_to_fixture(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            remote = base / "remote.git"
            repo = base / "repo"
            git(base, "init", "-q", "--bare", "-b", "main", str(remote))
            repo.mkdir()
            git(repo, "init", "-q", "-b", "main")
            git(repo, "remote", "add", "origin", str(remote))
            (repo / "a.txt").write_text("1\n")
            git(repo, "add", "a.txt")
            git(repo, "commit", "-q", "-m", "c1")
            git(repo, "push", "-q", "--no-verify", "origin", "main")
            log = base / "observed.txt"
            hook = repo / ".git" / "hooks" / "pre-push"
            hook.write_text(
                "#!/bin/sh\n"
                "{ echo \"ARGS: $1 $2\"; echo '--- STDIN ---'; cat; echo '--- END ---'; } >> \"%s\"\n"
                "exit 0\n" % log)
            hook.chmod(0o755)
            r = subprocess.run(["git", "push", "origin", "main"], cwd=str(repo),
                               env=_env(), capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            observed = log.read_text() if log.exists() else "HOOK NOT INVOKED on up-to-date push\n"
            normalized = observed.replace(str(remote), "<remote-url>")
            self.assertIn("--- STDIN ---\n--- END ---", normalized)  # empty stdin
            self.assertEqual(normalized, FIXTURE.read_text())  # read-only


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(suite)
    n = result.testsRun
    if result.wasSuccessful() and n >= 1:
        print("PREPUSH-WIRING-OK %d" % n)
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
