#!/usr/bin/env python3
"""Unit tests for .githooks/check-push-grant.py (spec env-confine R2).

Stdlib-only unittest. Every test builds a temp grant dir and temp git repos.
It never reads or writes the real account home: the checker is always given
`--grant-dir`, except in the F1 tests, which import the module and monkeypatch
`pwd.getpwuid` to a temp dir.

CLI contract assumed (R2): `check-push-grant.py [--grant-dir D] <remote-name>
<remote-url> <pre-push-stdin-text>`; exit 0 = every gated line covered,
exit 1 = block (reason on stderr).

Prints `PUSHGRANT-TESTS-OK <count>` and exits 0 only if all tests passed and
count >= 1.
"""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import pwd
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
CHECKER = ROOT / ".githooks" / "check-push-grant.py"
ZERO = "0" * 40
URL = "https://example.invalid/acme/widgets.git"
MAIN = "refs/heads/main"


def _git_env():
    return {
        "PATH": "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin",
        "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
        "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
        "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
        "HOME": "/nonexistent-home-for-tests",
    }


def git(cwd, *args):
    r = subprocess.run(["git", *args], cwd=str(cwd), env=_git_env(),
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (args, r.stderr))
    return r.stdout.strip()


def grant_name(sha, ref):
    return "%s-%s.json" % (sha, hashlib.sha256(ref.encode("utf-8")).hexdigest())


def write_grant(gdir, sha, ref, url=URL, issued_at=None, ttl=3600,
                json_ref=None, json_sha=None, raw=None):
    gdir = Path(gdir)
    gdir.mkdir(parents=True, exist_ok=True)
    now = int(time.time()) if issued_at is None else issued_at
    path = gdir / grant_name(sha, ref)
    if raw is not None:
        path.write_text(raw)
        return path
    path.write_text(json.dumps({
        "remote_url": url,
        "remote_ref": json_ref if json_ref is not None else ref,
        "sha": json_sha if json_sha is not None else sha,
        "issued_at": now,
        "expires_at": now + ttl,
        "session_id": "test-session",
    }))
    return path


def stdin_line(local_ref, local_sha, remote_ref, remote_sha):
    return "%s %s %s %s\n" % (local_ref, local_sha, remote_ref, remote_sha)


class Base(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory()
        cls.repo = Path(cls._tmp.name) / "repo"
        cls.repo.mkdir()
        git(cls.repo, "init", "-q", "-b", "main")
        (cls.repo / "a.txt").write_text("1\n")
        git(cls.repo, "add", "a.txt")
        git(cls.repo, "commit", "-q", "-m", "c1")
        cls.c1 = git(cls.repo, "rev-parse", "HEAD")
        (cls.repo / "a.txt").write_text("2\n")
        git(cls.repo, "commit", "-q", "-am", "c2")
        cls.c2 = git(cls.repo, "rev-parse", "HEAD")
        git(cls.repo, "checkout", "-q", "-b", "side", cls.c1)
        (cls.repo / "b.txt").write_text("x\n")
        git(cls.repo, "add", "b.txt")
        git(cls.repo, "commit", "-q", "-m", "diverged")
        cls.d = git(cls.repo, "rev-parse", "HEAD")
        git(cls.repo, "checkout", "-q", "main")
        git(cls.repo, "tag", "-a", "v2", "-m", "annotated", cls.c2)
        cls.tag_obj = git(cls.repo, "rev-parse", "refs/tags/v2")
        cls.peeled = git(cls.repo, "rev-parse", "refs/tags/v2^{commit}")

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()

    def setUp(self):
        self._gt = tempfile.TemporaryDirectory()
        self.gdir = Path(self._gt.name) / "push-grants"
        self.gdir.mkdir()

    def tearDown(self):
        self._gt.cleanup()

    def run_checker(self, stdin_text, env_extra=None, url=URL, gdir=None):
        env = {"PATH": "/usr/bin:/bin"}
        env.update(env_extra or {})
        gdir = self.gdir if gdir is None else gdir
        return subprocess.run(
            [sys.executable, str(CHECKER), "--grant-dir", str(gdir),
             "origin", url, stdin_text],
            cwd=str(self.repo), env=env, capture_output=True, text=True)

    def main_line(self, local_sha=None, remote_sha=ZERO):
        return stdin_line(MAIN, local_sha or self.c2, MAIN, remote_sha)


class GrantBasics(Base):
    def test_valid_grant_main_exit0(self):
        write_grant(self.gdir, self.c2, MAIN)
        r = self.run_checker(self.main_line())
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_different_sha_exit1(self):
        write_grant(self.gdir, self.c1, MAIN)
        r = self.run_checker(self.main_line())
        self.assertEqual(r.returncode, 1)
        self.assertIn(MAIN, r.stderr)

    def test_different_remote_url_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, url="https://other.invalid/x.git")
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_expired_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, issued_at=int(time.time()) - 2000)
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_future_60s_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, issued_at=int(time.time()) + 60)
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_future_3s_inside_skew_exit0(self):
        write_grant(self.gdir, self.c2, MAIN, issued_at=int(time.time()) + 3)
        r = self.run_checker(self.main_line())
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_ttl_3601_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, ttl=3601)
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_old_900_second_grant_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, ttl=900)
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_ttl_3599_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, ttl=3599)
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_no_file_exit1(self):
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_truncated_json_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, raw='{"remote_url": "' + URL + '", "remote_r')
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_json_remote_ref_differs_exit1(self):
        write_grant(self.gdir, self.c2, MAIN, json_ref="refs/heads/other")
        self.assertEqual(self.run_checker(self.main_line()).returncode, 1)

    def test_feature_branch_without_grant_exit0(self):
        line = stdin_line("refs/heads/feat", self.c2, "refs/heads/feat", ZERO)
        r = self.run_checker(line)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_tag_without_grant_exit0(self):
        line = stdin_line("refs/tags/v1", self.c2, "refs/tags/v1", ZERO)
        r = self.run_checker(line)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_main_plus_tag_one_uncovered_main_exit1(self):
        stdin = self.main_line() + stdin_line("refs/tags/v1", self.c2, "refs/tags/v1", ZERO)
        r = self.run_checker(stdin)
        self.assertEqual(r.returncode, 1)
        self.assertIn(MAIN, r.stderr)

    def test_main_granted_plus_tag_ungranted_exit0(self):
        write_grant(self.gdir, self.c2, MAIN)
        stdin = self.main_line() + stdin_line("refs/tags/v1", self.c2, "refs/tags/v1", ZERO)
        r = self.run_checker(stdin)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_pass_does_not_modify_or_remove_grant(self):
        p = write_grant(self.gdir, self.c2, MAIN)
        before = (p.read_bytes(), p.stat().st_mtime_ns)
        self.assertEqual(self.run_checker(self.main_line()).returncode, 0)
        self.assertTrue(p.exists())
        self.assertEqual((p.read_bytes(), p.stat().st_mtime_ns), before)
        self.assertEqual([x.name for x in self.gdir.iterdir()], [p.name])


class Deletion(Base):
    TAG = "refs/tags/v1"

    def test_delete_main_no_grant_exit1(self):
        line = stdin_line("(delete)", ZERO, MAIN, self.c2)
        self.assertEqual(self.run_checker(line).returncode, 1)

    def test_delete_main_zero_grant_exit0(self):
        write_grant(self.gdir, ZERO, MAIN)
        r = self.run_checker(stdin_line("(delete)", ZERO, MAIN, self.c2))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_delete_main_old_tip_grant_exit1(self):
        write_grant(self.gdir, self.c2, MAIN)
        self.assertEqual(
            self.run_checker(stdin_line("(delete)", ZERO, MAIN, self.c2)).returncode, 1)

    def test_delete_tag_no_grant_exit0(self):
        line = stdin_line("(delete)", ZERO, self.TAG, self.c2)
        r = self.run_checker(line)
        self.assertEqual(r.returncode, 0, r.stderr)


class FastForward(Base):
    def test_ancestor_remote_with_grant_exit0(self):
        write_grant(self.gdir, self.c2, MAIN)
        r = self.run_checker(self.main_line(remote_sha=self.c1))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_diverged_remote_with_grant_exit1(self):
        write_grant(self.gdir, self.c2, MAIN)
        self.assertEqual(
            self.run_checker(self.main_line(remote_sha=self.d)).returncode, 1)

    def test_new_ref_zero_remote_with_grant_exit0(self):
        write_grant(self.gdir, self.c2, MAIN)
        r = self.run_checker(self.main_line(remote_sha=ZERO))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_remote_sha_unknown_locally_exit1(self):
        write_grant(self.gdir, self.c2, MAIN)
        self.assertEqual(
            self.run_checker(self.main_line(remote_sha="ab" * 20)).returncode, 1)

    def test_tag_moved_to_non_descendant_no_grant_exit0(self):
        ref = "refs/tags/v1"
        line = stdin_line(ref, self.c2, ref, self.d)
        r = self.run_checker(line)
        self.assertEqual(r.returncode, 0, r.stderr)


class StdinShapes(Base):
    def test_empty_stdin_exit1_no_ref_lines(self):
        r = self.run_checker("")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no ref lines", r.stderr)

    def test_unparseable_line_exit1(self):
        r = self.run_checker("garbage\n")
        self.assertEqual(r.returncode, 1)

    def test_annotated_tag_push_without_grant_exit0(self):
        ref = "refs/tags/v2"
        line = stdin_line(ref, self.tag_obj, ref, ZERO)
        r = self.run_checker(line)
        self.assertEqual(r.returncode, 0, r.stderr)


def load_checker_module():
    spec = importlib.util.spec_from_file_location("check_push_grant_under_test", str(CHECKER))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class HomeLookup(Base):
    """F1: the checker ignores FDE_STATE_DIR and $HOME; it follows pwd.getpwuid.

    Never touches the real home: pwd.getpwuid is monkeypatched to a temp dir
    and the checker's main runs in-process with that patch.
    """

    def fake_pw(self, home):
        real = pwd.getpwuid(os.getuid())
        fake = mock.Mock()
        fake.pw_dir = str(home)
        fake.pw_name = real.pw_name
        fake.pw_uid = real.pw_uid
        return fake

    def run_main(self, mod, args, env):
        buf_err, buf_out = io.StringIO(), io.StringIO()
        cwd = os.getcwd()
        os.chdir(str(self.repo))
        try:
            with mock.patch.dict(os.environ, env, clear=False), \
                    mock.patch.object(sys, "argv", ["check-push-grant.py"] + list(args)), \
                    contextlib.redirect_stderr(buf_err), contextlib.redirect_stdout(buf_out):
                try:
                    try:
                        rc = mod.main(list(args))
                    except TypeError:
                        rc = mod.main()
                except SystemExit as e:
                    rc = e.code
        finally:
            os.chdir(cwd)
        if rc is None:
            rc = 0
        return rc

    def test_real_home_follows_pwd_ignores_home_env(self):
        mod = load_checker_module()
        with tempfile.TemporaryDirectory() as pwhome, tempfile.TemporaryDirectory() as decoy:
            with mock.patch.object(pwd, "getpwuid", return_value=self.fake_pw(pwhome)), \
                    mock.patch.dict(os.environ, {"HOME": decoy}):
                got = mod.real_home()
            self.assertEqual(os.path.realpath(str(got)), os.path.realpath(pwhome))

    def test_fde_state_dir_grant_not_honoured(self):
        mod = load_checker_module()
        with tempfile.TemporaryDirectory() as pwhome, tempfile.TemporaryDirectory() as state:
            write_grant(Path(state) / "push-grants", self.c2, MAIN)
            with mock.patch.object(pwd, "getpwuid", return_value=self.fake_pw(pwhome)):
                rc = self.run_main(mod, ["origin", URL, self.main_line()],
                                   {"FDE_STATE_DIR": state})
            self.assertEqual(rc, 1)

    def test_pw_dir_grant_honoured_with_fde_state_dir_decoy(self):
        mod = load_checker_module()
        with tempfile.TemporaryDirectory() as pwhome, tempfile.TemporaryDirectory() as decoy:
            write_grant(Path(pwhome) / ".fde" / "push-grants", self.c2, MAIN)
            with mock.patch.object(pwd, "getpwuid", return_value=self.fake_pw(pwhome)):
                rc = self.run_main(mod, ["origin", URL, self.main_line()],
                                   {"FDE_STATE_DIR": decoy})
            self.assertEqual(rc, 0)

    def test_home_env_decoy_grant_not_honoured(self):
        mod = load_checker_module()
        with tempfile.TemporaryDirectory() as pwhome, tempfile.TemporaryDirectory() as decoy:
            write_grant(Path(decoy) / ".fde" / "push-grants", self.c2, MAIN)
            with mock.patch.object(pwd, "getpwuid", return_value=self.fake_pw(pwhome)):
                rc = self.run_main(mod, ["origin", URL, self.main_line()],
                                   {"HOME": decoy})
            self.assertEqual(rc, 1)

    def test_real_home_marker_present_exactly_once(self):
        src = CHECKER.read_text()
        lines = [ln for ln in src.splitlines() if ln.strip() == "# HOME-LOOKUP"]
        self.assertEqual(len(lines), 1)


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(suite)
    n = result.testsRun
    if result.wasSuccessful() and n >= 1:
        print("PUSHGRANT-TESTS-OK %d" % n)
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
