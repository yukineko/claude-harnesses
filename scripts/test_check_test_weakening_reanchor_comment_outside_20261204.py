#!/usr/bin/env python3
"""RED repro (2026-12-04): the assertion-changed shape (scripts/weakening_reanchor_args.py)
requires everything outside the `#[test] fn` bodies to be byte-identical. A real
re-anchor also rewrites COMMENTS outside the fn body (the `//` block above the
`hostile!(..)` invocation and the `///` doc of the fn), so the gate stays UNDETERMINED
(exit 2), which cannot be acknowledged. Real case: red-dollar-deny staged change to
crates/blastguard/tests/non_shell_code_heredoc_failopen_probe_20261111.rs
(`target_var_ruled_allow`).

Spec: when the only differences outside fn bodies are comments (`//`, `///`, `//!`,
`/* */`), compare with comments masked, so the "outside identical" precondition holds.
`//` inside a string literal is NOT a comment.

(1) RED  re-anchor + outside comment rewrites, no ack -> rc 1, assertion-changed, no "undetermined".
(2) RED  same, with ack line                          -> rc 0.
(3) GREEN guard: outside CODE also changed (const value / invocation arg) -> non-zero even acked.
(4) GREEN guard: a `//` line INSIDE a string literal changed -> non-zero even acked.
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/comment_outside.rs"

TEMPLATE = """\
macro_rules! hostile {
    ($name:ident, $v:expr) => {
        #[test]
        fn $name() {
            assert_eq!($v, 1);
            assert_ne!($v, 2);
        }
    };
}

"""

CONST_LINE = 'const URL: &str = "see http://a.example/x";\n'

OUTSIDE_BASE = """\
hostile!(target_glob, 1);
// Re-anchored to user ruling 2026-11-18: the old tail was `ls`, so the body
// landing in the file is never run and the ruling makes it Allow.
hostile!(target_var, 1);

/// Ruling 2026-11-18 side of `target_var`'s old command: only `ls`, data, Allow.
"""
OUTSIDE_COMMENTS_REWRITTEN = """\
hostile!(target_glob, 1);
// Re-anchored to user ruling 2026-12-04 (any `$` is Deny): the old tail was
// `ls`; the command is now denied and the test below asserts that.
hostile!(target_var, 1);

/// `target_var`'s old command: only `ls`. Allow under 2026-11-18; Deny under 2026-12-04.
"""

TEST_BASE = """\
#[test]
fn target_var_ruled_allow() {
    let d = decide("x");
    assert_eq!(d, "allow", "ruling 2026-11-18");
}
"""
TEST_REANCHORED = TEST_BASE.replace(
    '    assert_eq!(d, "allow", "ruling 2026-11-18");\n',
    '    // re-anchored: ruling 2026-12-04 any $ -> Deny (was allow).\n'
    '    assert_eq!(d, "deny", "ruling 2026-12-04");\n')

ACK = (f"test-weakening-justified: {REL}:assertion-changed - "
       "ruling 2026-12-04 re-anchor allow to deny\n")


def doc(outside: str, test: str, const_line: str = CONST_LINE) -> str:
    return TEMPLATE + const_line + outside + test


class CommentOutside(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twco.")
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
        self.assertIn("comment_outside.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr


class Positives(CommentOutside):
    def test_red_reanchor_with_outside_comment_rewrites_is_assertion_changed(self) -> None:
        rc, out = self.scan(doc(OUTSIDE_BASE, TEST_BASE),
                            doc(OUTSIDE_COMMENTS_REWRITTEN, TEST_REANCHORED))
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 1, out)
        self.assertIn("assertion-changed", out)
        self.assertIn(REL, out)

    def test_red_reanchor_with_outside_comment_rewrites_and_ack_is_clean(self) -> None:
        rc, out = self.scan(doc(OUTSIDE_BASE, TEST_BASE),
                            doc(OUTSIDE_COMMENTS_REWRITTEN, TEST_REANCHORED),
                            "re-anchor a test\n\n" + ACK)
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 0, out)


class Negatives(CommentOutside):
    def test_guard_outside_const_value_also_changed_stays_non_clean_even_acked(self) -> None:
        after = doc(OUTSIDE_COMMENTS_REWRITTEN, TEST_REANCHORED,
                    CONST_LINE.replace("a.example", "b.example"))
        rc, out = self.scan(doc(OUTSIDE_BASE, TEST_BASE), after, "x\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)

    def test_guard_outside_invocation_argument_also_changed_stays_non_clean_even_acked(self) -> None:
        changed = OUTSIDE_COMMENTS_REWRITTEN.replace("hostile!(target_var, 1);",
                                                     "hostile!(target_var, 2);")
        self.assertNotEqual(changed, OUTSIDE_COMMENTS_REWRITTEN, "anti-vacuity")
        rc, out = self.scan(doc(OUTSIDE_BASE, TEST_BASE), doc(changed, TEST_REANCHORED),
                            "x\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)

    def test_guard_double_slash_inside_string_literal_changed_stays_non_clean(self) -> None:
        # `//` inside a literal is code, not a comment: changing it must not be masked.
        before = doc(OUTSIDE_BASE, TEST_BASE)
        after = doc(OUTSIDE_COMMENTS_REWRITTEN, TEST_REANCHORED,
                    CONST_LINE.replace("//a.example/x", "//a.example/y"))
        self.assertIn("//a.example/y", after, "anti-vacuity")
        rc, out = self.scan(before, after, "x\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
