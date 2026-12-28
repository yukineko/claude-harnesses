#!/usr/bin/env python3
"""Backlog 0802da5f — RED tests: committed *.bak files must not exist / be addable.

R1 the git index contains no `*.bak` path.
R2 scripts/check-no-bak.py (run with cwd = a git repo, no arguments) exits
   non-zero naming the path when the staged diff ADDS a `*.bak` file, exits 0
   when it does not, and exits non-zero (fail-closed) when the staged list
   cannot be read (cwd is not a git repo).
R3 .githooks/pre-commit invokes check-no-bak.py.

What these tests DO NOT PROVE:
  * They do not prove the hook actually blocks a real `git commit` end to end
    (R3 only checks that the hook text invokes the script, not that the
    invocation is reachable or its exit code is propagated).
  * They do not pin the script's CLI (no flags are passed; a `--staged` flag
    the implementation may require for the hook is not exercised).
  * They do not cover .bak variants (`.BAK`, `foo.bak.orig`), renames or
    modifications of an already-tracked .bak, deletions, or paths with
    spaces/newlines.
  * R1 is a snapshot of the index of the repo the tests run in; it does not
    prevent a later commit from re-adding a .bak (that is R2's job).

Run: python3 -m pytest scripts/test_backlog_0802da5f.py
 or: python3 -m unittest scripts.test_backlog_0802da5f  (from the repo root)
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent
SCRIPT = SRC / "scripts" / "check-no-bak.py"
HOOK = SRC / ".githooks" / "pre-commit"


def _git(cwd, *args):
    env = dict(os.environ)
    for k in list(env):
        if k.startswith("GIT_"):
            del env[k]
    return subprocess.run(
        ["git", *args],
        cwd=cwd,
        capture_output=True,
        text=True,
        env=env,
        check=True,
    )


class IndexHasNoBak(unittest.TestCase):
    def test_r1_no_bak_path_in_index(self):
        out = _git(SRC, "ls-files", "-z").stdout
        baks = [p for p in out.split("\0") if p.endswith(".bak")]
        self.assertEqual(baks, [], f"tracked .bak files: {baks}")


class CheckNoBakScript(unittest.TestCase):
    def _repo(self):
        root = Path(tempfile.mkdtemp(prefix="0802da5f-"))
        self.addCleanup(shutil.rmtree, root, True)
        _git(root, "init", "-q")
        _git(root, "config", "user.email", "t@example.invalid")
        _git(root, "config", "user.name", "t")
        (root / "seed.txt").write_text("seed\n")
        _git(root, "add", "seed.txt")
        _git(root, "commit", "-q", "-m", "seed")
        return root

    def _run(self, cwd):
        return subprocess.run(
            [sys.executable, str(SCRIPT)],
            cwd=cwd,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
        )

    def test_r2_script_exists(self):
        self.assertTrue(SCRIPT.is_file(), f"missing {SCRIPT}")

    def test_r2_blocks_staged_bak_and_names_path(self):
        root = self._repo()
        (root / "sub").mkdir()
        (root / "sub" / "Cargo.toml.bak").write_text("x\n")
        _git(root, "add", "sub/Cargo.toml.bak")
        p = self._run(root)
        self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("sub/Cargo.toml.bak", p.stdout + p.stderr)

    def test_r2_allows_staged_diff_without_bak(self):
        root = self._repo()
        (root / "ok.txt").write_text("y\n")
        _git(root, "add", "ok.txt")
        p = self._run(root)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)

    def test_r2_fail_closed_when_not_a_git_repo(self):
        d = Path(tempfile.mkdtemp(prefix="0802da5f-nogit-"))
        self.addCleanup(shutil.rmtree, d, True)
        # A missing script also exits non-zero; require it to exist so this
        # cannot pass vacuously.
        self.assertTrue(SCRIPT.is_file(), f"missing {SCRIPT}")
        p = self._run(d)
        self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertNotIn("can't open file", p.stderr)


class HookRunsScript(unittest.TestCase):
    def test_r3_pre_commit_invokes_check_no_bak(self):
        text = HOOK.read_text()
        live = [
            ln
            for ln in text.splitlines()
            if not ln.lstrip().startswith("#") and "check-no-bak.py" in ln
        ]
        self.assertTrue(
            live, "no non-comment line in .githooks/pre-commit runs check-no-bak.py"
        )


if __name__ == "__main__":
    unittest.main()
