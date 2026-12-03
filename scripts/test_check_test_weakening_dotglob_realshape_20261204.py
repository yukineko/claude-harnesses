#!/usr/bin/env python3
"""RED repro (2026-12-04): check-test-weakening still raises UNDETERMINED for the
REAL dotglob change, although the minimal fixture
(test_check_test_weakening_macro_stricter_reanchor_20261204.py, red_1) passes.

Gate output (verbatim) for the real change:
  check-test-weakening: undetermined -- crates/blastguard/tests/dotglob_glob_dotname_failopen_20261120.rs: #[test] inside a macro_rules! template in a file that exists at the base -- the change is not one of the proven-safe shapes (invocation counting included), so removed generated tests cannot be ruled out

Fixtures (verbatim copies, no reduction):
  scripts/testdata/weakening_dotglob_base.rs.txt  = `git show main:crates/blastguard/tests/dotglob_glob_dotname_failopen_20261120.rs` at 4ba44f189
  scripts/testdata/weakening_dotglob_after.rs.txt = the staged file in the reanchor-v2 worktree
The change: the `pins!` row `pin_own_zsh_d_qualifier_tee_star: "..." => AD;` is
removed and an explicit `#[test] fn pin_own_zsh_d_qualifier_tee_star()` (same
name, stricter expectation D) plus a comment block is added before the `pins!`.

Assertion: the gate output must not contain "undetermined" (clean or an
ordinary ackable finding are both acceptable).
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "check-test-weakening.py"
BASE = (HERE / "testdata" / "weakening_dotglob_base.rs.txt").read_text()
AFTER = (HERE / "testdata" / "weakening_dotglob_after.rs.txt").read_text()
REL = Path("crates") / "blastguard" / "tests" / "dotglob_glob_dotname_failopen_20261120.rs"


class RealShape(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twreal.")
        self.addCleanup(td.cleanup)
        self.tmp = Path(os.path.realpath(td.name))
        home = self.tmp / "home"
        home.mkdir()
        self.env = {
            "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
            "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
            "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
            "HOME": str(home), "TMPDIR": str(self.tmp), "LC_ALL": "C",
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        }
        self.repo = self.tmp / "repo"
        self.file = self.repo / REL
        self.file.parent.mkdir(parents=True)
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, base: str, after: str) -> tuple[int, str]:
        self.file.write_text(base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn(REL.name, self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text("stricter re-anchor\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def test_red_real_dotglob_reanchor_not_undetermined(self) -> None:
        rc, out = self.scan(BASE, AFTER)
        self.assertNotIn("undetermined", out.lower(), f"rc={rc}\n{out}")


if __name__ == "__main__":
    unittest.main()
