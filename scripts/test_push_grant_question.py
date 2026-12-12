#!/usr/bin/env python3
"""Tests for scripts/push-grant-question.py (spec env-confine R7).

`push-grant-question.py <remote-name> <remote-url> <remote-ref> <sha>` run
inside a git repo prints the AskUserQuestion text: the marker, the
`git log --oneline` of the unpushed range and a `git diff --stat`.

Prints `PUSHGRANT-QUESTION-OK <count>` only on full success.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HELPER = ROOT / "scripts" / "push-grant-question.py"
URL = "https://example.invalid/acme/widgets.git"
ZERO = "0" * 40


def _env():
    return {
        "PATH": "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin",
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


class QuestionHelper(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory()
        cls.repo = Path(cls._tmp.name) / "repo"
        cls.repo.mkdir()
        git(cls.repo, "init", "-q", "-b", "main")
        (cls.repo / "base.txt").write_text("base\n")
        git(cls.repo, "add", "base.txt")
        git(cls.repo, "commit", "-q", "-m", "base commit")
        cls.base = git(cls.repo, "rev-parse", "HEAD")
        git(cls.repo, "update-ref", "refs/remotes/origin/main", cls.base)
        cls.subjects = ["alpha change", "bravo change", "charlie change"]
        for i, s in enumerate(cls.subjects):
            (cls.repo / ("f%d.txt" % i)).write_text("content %d\n" % i)
            git(cls.repo, "add", "f%d.txt" % i)
            git(cls.repo, "commit", "-q", "-m", s)
        cls.tip = git(cls.repo, "rev-parse", "HEAD")

        # A second repo without any remote-tracking ref.
        cls.bare = Path(cls._tmp.name) / "norem"
        cls.bare.mkdir()
        git(cls.bare, "init", "-q", "-b", "main")
        (cls.bare / "x.txt").write_text("x\n")
        git(cls.bare, "add", "x.txt")
        git(cls.bare, "commit", "-q", "-m", "only")
        cls.bare_tip = git(cls.bare, "rev-parse", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()

    def run_helper(self, cwd, remote_ref, sha):
        return subprocess.run(
            [sys.executable, str(HELPER), "origin", URL, remote_ref, sha],
            cwd=str(cwd), env=_env(), capture_output=True, text=True)

    def test_output_has_marker_log_and_diffstat(self):
        r = self.run_helper(self.repo, "refs/heads/main", self.tip)
        self.assertEqual(r.returncode, 0, r.stderr)
        marker = "[push-grant %s refs/heads/main %s]" % (URL, self.tip)
        self.assertIn(marker, r.stdout)
        for s in self.subjects:
            self.assertIn(s, r.stdout)
        short = {git(self.repo, "rev-parse", "--short", "HEAD~%d" % i) for i in range(3)}
        for sh in short:
            self.assertIn(sh, r.stdout)
        self.assertNotIn("base commit", r.stdout)
        self.assertIn("files changed", r.stdout.replace("file changed", "files changed"))

    def test_missing_remote_tracking_ref_exit1_empty_stdout(self):
        r = self.run_helper(self.bare, "refs/heads/main", self.bare_tip)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stdout, "")

    def test_deletion_names_ref_and_last_known_sha(self):
        r = self.run_helper(self.repo, "refs/heads/main", ZERO)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("refs/heads/main", r.stdout)
        self.assertIn(self.base, r.stdout)
        self.assertIn("[push-grant %s refs/heads/main %s]" % (URL, ZERO), r.stdout)

    def test_prints_new_label_and_says_other_label_does_not_approve(self):
        r = self.run_helper(self.repo, "refs/heads/main", self.tip)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("push を許可する", r.stdout)
        self.assertIn("批准する", r.stdout)
        # 批准する must be named only as NOT approving a push.
        for ln in r.stdout.splitlines():
            if "批准する" in ln:
                self.assertTrue("not" in ln.lower() or "ない" in ln or "NOT" in ln
                                or "しない" in ln or "no grant" in ln.lower(), ln)
        self.assertNotIn("label exactly: 批准する", r.stdout)

    def test_tag_ref_exit1_empty_stdout(self):
        git(self.repo, "update-ref", "refs/tags/qv1", self.tip)
        for sha in (self.tip, ZERO):
            r = self.run_helper(self.repo, "refs/tags/qv1", sha)
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertEqual(r.stdout, "")

    def test_other_branch_ref_exit1_empty_stdout(self):
        git(self.repo, "update-ref", "refs/remotes/origin/feat", self.base)
        r = self.run_helper(self.repo, "refs/heads/feat", self.tip)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertEqual(r.stdout, "")


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(suite)
    n = result.testsRun
    if result.wasSuccessful() and n >= 1:
        print("PUSHGRANT-QUESTION-OK %d" % n)
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
