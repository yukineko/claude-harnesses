#!/usr/bin/env python3
"""RED repro (2026-12-04): re-anchoring an assert argument in an ordinary
`#[test] fn` (outside the template) of a file that holds a `macro_rules!` test
template makes check-test-weakening UNDETERMINED (exit 2). UNDETERMINED cannot be
acknowledged by a `test-weakening-justified:` line, so a ruling-backed re-anchor has
no way to be committed. Real case: red-dollar-deny branch,
crates/blastguard/tests/non_shell_code_heredoc_failopen_probe_20261111.rs,
`target_var_ruled_allow`: assert_eq!(d, "allow", ..) -> assert_eq!(d, "deny", ..)
with a `// re-anchored: ruling 2026-12-04 ...` comment.

Spec: templates, invocations, attribute counts, fn heads and everything outside fn
bodies identical, and the change is only the ARGUMENTS of assert-family macros inside
`#[test] fn` bodies (assert count and order identical) -> exit 1 (weakened) with a
finding of kind `assertion-changed`; that finding is acknowledged by
`test-weakening-justified: <path>:assertion-changed - <reason>` -> exit 0.

(1) RED  re-anchor, no ack  -> rc 1, output names assertion-changed + path, no "undetermined".
(2) RED  re-anchor + ack    -> rc 0.
(3) GREEN guard: an assert deleted stays non-zero even with an assertion-changed ack.
(4) GREEN guard: a non-assert statement changed as well stays non-zero.
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/reanchor.rs"

TEMPLATE = """\
macro_rules! case {
    ($name:ident, $v:expr) => {
        #[test]
        fn $name() {
            assert_eq!($v, 1);
            assert_ne!($v, 2);
        }
    };
}

"""
INVOCATIONS = "case!(a, 1);\ncase!(b, 1);\ncase!(c, 1);\n"

TESTS_BASE = """\

#[test]
fn target_var_ruled_allow() {
    let d = decide("x");
    assert_eq!(d, "allow", "target var must be allowed");
    assert!(ok(&d), "decision well-formed");
}
"""
# Argument-only re-anchor with a marker comment (comment lines are not code).
TESTS_REANCHORED = TESTS_BASE.replace(
    '    assert_eq!(d, "allow", "target var must be allowed");\n',
    '    // re-anchored: ruling 2026-12-04 (a marked deny is the detector\'s Ask)\n'
    '    assert_eq!(d, "deny", "target var must be denied");\n')
# (3) one assert deleted.
TESTS_ASSERT_DELETED = TESTS_BASE.replace(
    '    assert!(ok(&d), "decision well-formed");\n', "")
# (4) re-anchor AND a non-assert statement changed.
TESTS_REANCHOR_PLUS_STMT = TESTS_REANCHORED.replace('decide("x")', 'decide("y")')

ACK = (f"test-weakening-justified: {REL}:assertion-changed - "
       "ruling 2026-12-04 re-anchor allow to deny\n")


class Reanchor(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twra.")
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
        self.file = self.repo / REL

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, before: str, after: str, msg_text: str = "edit a test\n") -> tuple[int, str]:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the file")
        self.file.write_text(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("reanchor.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    @staticmethod
    def doc(tests: str) -> str:
        return TEMPLATE + INVOCATIONS + tests


class Positives(Reanchor):
    def test_red_reanchor_without_ack_is_weakened_assertion_changed(self) -> None:
        rc, out = self.scan(self.doc(TESTS_BASE), self.doc(TESTS_REANCHORED))
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 1, out)
        self.assertIn("assertion-changed", out)
        self.assertIn(REL, out)

    def test_red_reanchor_with_ack_line_is_clean(self) -> None:
        rc, out = self.scan(self.doc(TESTS_BASE), self.doc(TESTS_REANCHORED),
                            "re-anchor a test\n\n" + ACK)
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 0, out)


class Negatives(Reanchor):
    def test_guard_assert_deleted_stays_non_clean_even_with_changed_ack(self) -> None:
        rc, out = self.scan(self.doc(TESTS_BASE), self.doc(TESTS_ASSERT_DELETED),
                            "drop an assert\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)

    def test_guard_reanchor_plus_nonassert_statement_change_stays_non_clean(self) -> None:
        self.assertNotEqual(TESTS_REANCHOR_PLUS_STMT, TESTS_REANCHORED, "anti-vacuity")
        rc, out = self.scan(self.doc(TESTS_BASE), self.doc(TESTS_REANCHOR_PLUS_STMT))
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
