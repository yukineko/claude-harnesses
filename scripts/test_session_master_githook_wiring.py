#!/usr/bin/env python3
"""Wiring tests for the session-master step in .githooks/pre-push and
.githooks/pre-commit (contract item 9, orch 2026-12-13 git-hook join).

The WHOLE hook is run as a subprocess from a temp git repo (same approach as
scripts/test_pre_push_grant_wiring.py); the hook is not factored into a
sourceable unit. SESSION_MASTER_BIN points at a stub that records its argv and
exits with a chosen code.

Observation points (the only things asserted):
  * stub argv file  -> was session-master called, and with what
  * pre-push rc / stderr -> blocked? Because the session-master step runs BEFORE
    the push-grant step, a session-master refusal never prints the grant prompt
    ("push を許可する"), while a pass reaches the grant block (empty home, no grant).
  * pre-commit rc -> compared with a no-session-id baseline run of the same hook
    (session-master must never change the verdict).
Not proven here: that the real binary resolves from installed_plugins.json.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

PRE_PUSH = ROOT / ".githooks" / "pre-push"
PRE_COMMIT = ROOT / ".githooks" / "pre-commit"
MAIN = "refs/heads/main"
GRANT_PROMPT = "push を許可する"


def _env(extra=None):
    e = {
        "PATH": "/usr/bin:/bin",
        "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
        "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
        "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
        "HOME": "/nonexistent-home-for-tests",
    }
    if extra:
        e.update(extra)
    return e


def git(cwd, *args):
    r = subprocess.run(["git", *args], cwd=str(cwd), env=_env(),
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (args, r.stderr))
    return r.stdout.strip()


class Base(unittest.TestCase):
    def setUp(self):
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
        for src in (PRE_PUSH, PRE_COMMIT):
            dst = self.hook_dir / src.name
            shutil.copy(str(src), str(dst))
            dst.chmod(0o755)
        self.url = str(self.remote)
        self.sha = git(self.repo, "rev-parse", "HEAD")
        self.argv_log = base / "stub-argv.txt"

    def tearDown(self):
        self.tmp.cleanup()

    def make_stub(self, code):
        stub = Path(self.tmp.name) / "stub-session-master"
        stub.write_text(
            '#!/bin/sh\nprintf "%%s\\n" "$*" >> "%s"\nexit %d\n'
            % (self.argv_log, code))
        stub.chmod(0o755)
        return stub

    def calls(self):
        if not self.argv_log.exists():
            return []
        return [ln for ln in self.argv_log.read_text().splitlines() if ln]

    def run_push(self, extra_env):
        try:
            import prepush_grant_support as s
            s.install_checker(self.hook_dir, self.home)
        except Exception as e:  # fail loudly: an unpatched checker reads real HOME
            raise RuntimeError("cannot install test checker: %s" % e)
        stdin = "%s %s %s %s\n" % (MAIN, self.sha, MAIN, "0" * 40)
        return subprocess.run(
            [str(self.hook_dir / "pre-push"), "origin", self.url],
            input=stdin, cwd=str(self.repo), env=_env(extra_env),
            capture_output=True, text=True, timeout=300)

    def run_commit_hook(self, extra_env):
        (self.repo / "b.txt").write_text("2\n")
        git(self.repo, "add", "b.txt")
        return subprocess.run(
            [str(self.hook_dir / "pre-commit")],
            cwd=str(self.repo), env=_env(extra_env),
            capture_output=True, text=True, timeout=300)


class PrePushWiring(Base):
    def test_control_no_session_id_reaches_grant_block_and_stub_untouched(self):
        stub = self.make_stub(1)
        r = self.run_push({"SESSION_MASTER_BIN": str(stub)})
        self.assertEqual(self.calls(), [], "stub must not be called without a session id")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(GRANT_PROMPT, r.stderr)

    def test_empty_session_id_is_no_session(self):
        stub = self.make_stub(1)
        r = self.run_push({"SESSION_MASTER_BIN": str(stub),
                           "CLAUDE_CODE_SESSION_ID": ""})
        self.assertEqual(self.calls(), [])
        self.assertIn(GRANT_PROMPT, r.stderr)

    def test_stub_exit1_blocks_push_before_grant(self):
        stub = self.make_stub(1)
        r = self.run_push({"SESSION_MASTER_BIN": str(stub),
                           "CLAUDE_CODE_SESSION_ID": "sess-w1"})
        calls = self.calls()
        self.assertEqual(len(calls), 1, "stub must be called exactly once: %r" % calls)
        self.assertIn("git-hook", calls[0])
        self.assertIn("pre-push", calls[0])
        self.assertNotEqual(r.returncode, 0, r.stderr)
        self.assertNotIn(GRANT_PROMPT, r.stderr,
                         "member refusal must come before the grant step")

    def test_stub_exit0_passes_step_and_reaches_grant(self):
        stub = self.make_stub(0)
        r = self.run_push({"SESSION_MASTER_BIN": str(stub),
                           "CLAUDE_CODE_SESSION_ID": "sess-w2"})
        calls = self.calls()
        self.assertEqual(len(calls), 1, calls)
        self.assertIn("git-hook", calls[0])
        self.assertIn("pre-push", calls[0])
        self.assertIn(GRANT_PROMPT, r.stderr, r.stderr)

    def test_missing_binary_with_session_id_blocks(self):
        r = self.run_push({"SESSION_MASTER_BIN": str(Path(self.tmp.name) / "nope"),
                           "CLAUDE_CODE_SESSION_ID": "sess-w3"})
        self.assertNotEqual(r.returncode, 0, r.stderr)
        self.assertNotIn(GRANT_PROMPT, r.stderr,
                         "unresolvable binary must block before the grant step")


class PreCommitWiring(Base):
    def baseline_rc(self):
        return self.run_commit_hook({}).returncode

    def test_no_session_id_stub_not_called(self):
        stub = self.make_stub(1)
        self.run_commit_hook({"SESSION_MASTER_BIN": str(stub)})
        self.assertEqual(self.calls(), [])

    def test_session_id_calls_stub_with_pre_commit(self):
        stub = self.make_stub(0)
        self.run_commit_hook({"SESSION_MASTER_BIN": str(stub),
                              "CLAUDE_CODE_SESSION_ID": "sess-c1"})
        calls = self.calls()
        self.assertEqual(len(calls), 1, calls)
        self.assertIn("git-hook", calls[0])
        self.assertIn("pre-commit", calls[0])

    def test_stub_failure_does_not_change_verdict(self):
        base = self.baseline_rc()
        stub = self.make_stub(1)
        r = self.run_commit_hook({"SESSION_MASTER_BIN": str(stub),
                                  "CLAUDE_CODE_SESSION_ID": "sess-c2"})
        self.assertEqual(len(self.calls()), 1, "stub must have been called")
        self.assertEqual(r.returncode, base, r.stderr)

    def test_missing_binary_does_not_change_verdict(self):
        base = self.baseline_rc()
        r = self.run_commit_hook({
            "SESSION_MASTER_BIN": str(Path(self.tmp.name) / "nope"),
            "CLAUDE_CODE_SESSION_ID": "sess-c3"})
        self.assertEqual(r.returncode, base, r.stderr)


if __name__ == "__main__":
    unittest.main()
