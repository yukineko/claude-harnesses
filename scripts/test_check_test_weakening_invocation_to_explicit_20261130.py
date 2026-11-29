#!/usr/bin/env python3
"""RED repro (2026-11-30): check-test-weakening raises Undetermined (exit 2) for
a change that removes one invocation of a `macro_rules!` test template and
re-adds the SAME test name as an explicit `#[test] fn` (shape of
crates/blastguard/tests/subagent_heredoc_fp_20261108.rs, observed on branch
fix-e2ec043d). The other invocations are unchanged and the test count is
unchanged, so no test is removed; the gate must exit 0. (That the explicit
fn asserts a different expected verdict is a separate re-anchor question, not
what this gate is asked to decide here.)

Observed gate output on the real file (verbatim):
  check-test-weakening: undetermined — crates/blastguard/tests/subagent_heredoc_fp_20261108.rs:
  #[test] inside a macro_rules! template in a file that exists at the base --
  the change is not one of the proven-safe shapes (invocation counting
  included), so removed generated tests cannot be ruled out
  test-weakening: UNDETERMINED (exit 2)

User ruling 2026-11-30: gate false positive.

Convention: like its siblings, the target is a plain failing test (no
expectedFailure) until the gate is fixed.

Control (must hold today and after the fix):
  (a) removing one invocation with NO replacement -> non-zero

Repro: python3 -m pytest scripts/test_check_test_weakening_invocation_to_explicit_20261130.py -q
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"

HEADER = """\
fn check(u: &str) {
    assert_eq!(decide(u), "allow");
}

macro_rules! case {
    ($name:ident: $u:expr) => {
        #[test]
        fn $name() {
            check($u);
        }
    };
}

"""

INV_A = 'case!(case_alpha: "echo a");\n'
INV_B = 'case!(case_beta: "echo b");\n'
EXPLICIT_B = """\
#[test]
fn case_beta() {
    assert_eq!(decide("echo b"), "ask");
}
"""


class InvocationToExplicit(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twexp.")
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
        (self.repo / "crates" / "c" / "tests").mkdir(parents=True)
        self.git("init", "-q", "-b", "main")
        self.file = self.repo / "crates" / "c" / "tests" / "to_explicit.rs"

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def base(self, content: str) -> None:
        self.file.write_text(content)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")

    def change(self, content: str) -> None:
        self.file.write_text(content)
        self.git("add", "-A")
        self.assertIn("to_explicit.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")

    def scan(self) -> tuple[int, str]:
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("move invocation to explicit test\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    # ---- target (RED today: exit 2 Undetermined)
    def test_target_invocation_moved_to_same_named_explicit_test_passes(self) -> None:
        self.base(HEADER + INV_A + INV_B)
        after = HEADER + INV_A + "\n" + EXPLICIT_B
        # anti-vacuity: invocation B is gone, explicit fn of the same name exists
        self.assertNotIn("case!(case_beta", after)
        self.assertIn("fn case_beta()", after)
        self.change(after)
        rc, out = self.scan()
        self.assertEqual(rc, 0, out)

    # ---- control (holds today and after the fix)
    def test_control_a_invocation_removed_without_replacement_not_clean(self) -> None:
        self.base(HEADER + INV_A + INV_B)
        self.change(HEADER + INV_A)
        rc, out = self.scan()
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
