#!/usr/bin/env python3
"""backlog RED 915d852d: check-no-bak.py misses a rename to `*.bak`.

It reads only `--diff-filter=A`; `git mv f f.bak` is staged as a rename (R),
so a new `.bak` path enters the tree and the gate exits 0.

Skipped unless BACKLOG_REPRO=1. Does not prove: copies (C) detected as such.
"""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-no-bak.py"


@unittest.skipUnless(os.environ.get("BACKLOG_REPRO") == "1",
                     "backlog RED repro; set BACKLOG_REPRO=1 to run")
class RenameToBakIsBlocked(unittest.TestCase):
    def test_git_mv_to_bak_is_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
            env.update({
                "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
                "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
            })

            def git(*args):
                return subprocess.run(["git", *args], cwd=tmp, env=env, check=True,
                                      capture_output=True, text=True).stdout

            def gate():
                return subprocess.run([sys.executable, str(SCRIPT)], cwd=tmp, env=env,
                                      capture_output=True, text=True)

            git("init", "-q", "-b", "main")
            Path(tmp, "Cargo.toml").write_text("[package]\nname = \"x\"\n")
            git("add", "Cargo.toml")
            git("commit", "-q", "-m", "base")
            self.assertEqual(gate().returncode, 0, "control: nothing staged")

            git("mv", "Cargo.toml", "Cargo.toml.bak")
            self.assertTrue(git("diff", "--cached", "--name-status").startswith("R"),
                            "control: git stages this as a rename")
            r = gate()
            self.assertEqual(r.returncode, 1, f"rename to .bak passed: {r.stderr!r}")


if __name__ == "__main__":
    unittest.main()
