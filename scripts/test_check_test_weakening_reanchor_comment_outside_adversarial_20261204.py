#!/usr/bin/env python3
"""Adversarial probes (2026-12-04) for the comment-tolerant outside comparison in
scripts/weakening_reanchor_args.py (`reanchor_args_detail`, branch
fix-weakening-comment-outside, 86930a452).

Every case pairs a real argument-only re-anchor inside a `#[test] fn` body (the
ackable `assertion-changed` shape) with a change OUTSIDE the fn bodies that is
NOT a comment-only change (string content, live code, attributes, a macro
template). Such a commit is not the proven shape, so the gate must stay
UNDETERMINED: exit non-zero even with the assertion-changed ack line, and the
word "undetermined" in its output. At the base (234650ac2) the outside text had
to be byte-identical, so every case is Undetermined there.

(N1) NUL marker: a multi-line string literal whose content lines are NUL-only
     and ordinary text swap places. Both sides mask identically and the raw
     NUL-only line is dropped as if it were a marked comment line, so a changed
     string constant would be reported as "all other code identical".
(S1) `//` lines inside a multi-line string literal added.
(S2) `//` lines inside a raw string `r#"..."#` (holding a `"`) rewritten.
(B1) block comment closed earlier: a const line leaves the comment (live code).
(B2) `/*` and `*/` lines removed around a const (live code).
(A1) `#[test]` commented out on the re-anchored test fn.
(A2) `// #[test]` uncommented on a helper fn.
(D1) `///` doc on the test fn turned into `#[doc = ...]`.
(T1) a trailing comment after code changed.
(M1) a comment inside the `macro_rules!` template changed.
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/comment_outside_adv.rs"

TEMPLATE = """\
macro_rules! hostile {
    ($name:ident, $v:expr) => {
        // template comment
        #[test]
        fn $name() {
            assert_eq!($v, 1);
        }
    };
}

hostile!(target_glob, 1);
"""

TEST_BASE = """\
/// doc of the test
#[test]
fn target_var_ruled_allow() {
    let d = decide("x");
    assert_eq!(d, "allow", "ruling 2026-11-18");
}

// #[test]
fn helper() {
    let _ = 1;
}
"""
TEST_REANCHORED = TEST_BASE.replace('assert_eq!(d, "allow", "ruling 2026-11-18");',
                                    'assert_eq!(d, "deny", "ruling 2026-12-04");')

ACK = (f"test-weakening-justified: {REL}:assertion-changed - "
       "ruling 2026-12-04 re-anchor allow to deny\n")

NUL3 = "\0\0\0"


def doc(outside: str, test: str) -> str:
    return TEMPLATE + outside + test


class Adversarial(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twcoa.")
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

    def scan(self, before: str, after: str, msg_text: str) -> tuple[int, str]:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the file")
        self.file.write_text(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("comment_outside_adv.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def assert_ackable_never_clean(self, before: str, after: str) -> None:
        """Re-anchored 2026-12-06 by user ruling: the outside const is cut by the
        reachability proof (it does not interpret string contents, so `//` or NUL
        inside the string cannot hide a change); the plain-test re-anchor still
        needs an explicit ack. Without it: rc 1 and an `assertion-changed` finding
        naming target_var_ruled_allow, never clean; with the justified line: rc 0."""
        rc, out = self.scan(before, after, "x\n")
        self.assertNotEqual(rc, 0, "never clean without an ack: " + out)
        self.assertEqual(rc, 1, out)
        self.assertIn("assertion-changed", out, out)
        self.assertIn("target_var_ruled_allow", out, out)
        self.setUp()  # fresh temp repo: scan() commits a base and a branch once
        rc2, out2 = self.scan(before, after, "re-anchor a test\n\n" + ACK)
        self.assertEqual(rc2, 0, out2)

    def assert_undetermined_even_acked(self, before: str, after: str) -> None:
        rc, out = self.scan(before, after, "re-anchor a test\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("undetermined", out.lower(), out)

    # -- control: the re-anchor alone is the ackable shape (anti-vacuity) --------
    def test_control_reanchor_alone_is_ackable(self) -> None:
        rc, out = self.scan(doc("", TEST_BASE), doc("", TEST_REANCHORED),
                            "re-anchor a test\n\n" + ACK)
        self.assertEqual(rc, 0, out)

    # -- N1: NUL marker collision ---------------------------------------------------
    def test_n1_nul_only_string_lines_swapped_stays_undetermined(self) -> None:
        """Re-anchored 2026-12-06 by user ruling; the outside const is cut by the
        reachability proof, so the outcome is ackable, never clean. The name is
        kept (a rename would itself read as a removed test); it no longer means
        Undetermined."""
        before = f'const S: &str = "head\n{NUL3}\nabc\ntail";\n'
        after = f'const S: &str = "head\nabc\n{NUL3}\ntail";\n'
        self.assertEqual(len(before), len(after))
        self.assert_ackable_never_clean(doc(before, TEST_BASE), doc(after, TEST_REANCHORED))

    def test_n1_nul_only_string_lines_swapped_not_reported_as_assertion_changed(self) -> None:
        """Re-anchored 2026-12-06 by user ruling; the outside const is cut by the
        reachability proof, so the outcome is ackable, never clean. The name is
        kept; the plain-test re-anchor IS now reported as assertion-changed (the
        const swap itself must still not read as "all other code identical")."""
        before = f'const S: &str = "head\n{NUL3}\nabc\ntail";\n'
        after = f'const S: &str = "head\nabc\n{NUL3}\ntail";\n'
        rc, out = self.scan(doc(before, TEST_BASE), doc(after, TEST_REANCHORED), "x\n")
        self.assertNotIn("all other code identical", out, out)
        self.assertNotEqual(rc, 0, "never clean without an ack: " + out)
        self.assertEqual(rc, 1, out)
        self.assertIn("assertion-changed", out, out)
        self.assertIn("target_var_ruled_allow", out, out)
        self.setUp()
        rc2, out2 = self.scan(doc(before, TEST_BASE), doc(after, TEST_REANCHORED),
                              "re-anchor a test\n\n" + ACK)
        self.assertEqual(rc2, 0, out2)

    # -- S: `//` inside string literals ------------------------------------------
    def test_s1_double_slash_lines_added_inside_multiline_string(self) -> None:
        """Re-anchored 2026-12-06 by user ruling; the outside const is cut by the
        reachability proof, so the outcome is ackable, never clean."""
        before = 'const S: &str = "head\n// a\ntail";\n'
        after = 'const S: &str = "head\n// a\n// b\ntail";\n'
        self.assert_ackable_never_clean(doc(before, TEST_BASE), doc(after, TEST_REANCHORED))

    def test_s2_double_slash_lines_rewritten_inside_raw_string(self) -> None:
        """Re-anchored 2026-12-06 by user ruling; the outside const is cut by the
        reachability proof, so the outcome is ackable, never clean."""
        before = 'const R: &str = r#"head "q"\n// line one\n"#;\n'
        after = 'const R: &str = r#"head "q"\n// LINE ONE!!\n// extra\n"#;\n'
        self.assert_ackable_never_clean(doc(before, TEST_BASE), doc(after, TEST_REANCHORED))

    # -- B: block comments ----------------------------------------------------------
    def test_b1_block_comment_closed_earlier_makes_code_live(self) -> None:
        before = "/* note\nconst W: i32 = 1;\n*/\n"
        after = "/* note */\nconst W: i32 = 1;\n"
        self.assert_undetermined_even_acked(doc(before, TEST_BASE), doc(after, TEST_REANCHORED))

    def test_b2_block_comment_lines_removed_makes_code_live(self) -> None:
        before = "/*\n/* inner */\nconst Z: i32 = 3;\n*/\n"
        after = "/* inner */\nconst Z: i32 = 3;\n"
        self.assert_undetermined_even_acked(doc(before, TEST_BASE), doc(after, TEST_REANCHORED))

    # -- A: attributes via comments ---------------------------------------------------
    def test_a1_test_attribute_commented_out(self) -> None:
        after = TEST_REANCHORED.replace("#[test]\nfn target_var", "// #[test]\nfn target_var")
        self.assertNotEqual(after, TEST_REANCHORED)
        self.assert_undetermined_even_acked(doc("", TEST_BASE), doc("", after))

    def test_a2_test_attribute_uncommented_on_helper(self) -> None:
        after = TEST_REANCHORED.replace("// #[test]\nfn helper", "#[test]\nfn helper")
        self.assertNotEqual(after, TEST_REANCHORED)
        self.assert_undetermined_even_acked(doc("", TEST_BASE), doc("", after))

    # -- D: doc comment to attribute ------------------------------------------------
    def test_d1_doc_comment_to_doc_attribute(self) -> None:
        after = TEST_REANCHORED.replace("/// doc of the test\n", '#[doc = "doc of the test"]\n')
        self.assertNotEqual(after, TEST_REANCHORED)
        self.assert_undetermined_even_acked(doc("", TEST_BASE), doc("", after))

    # -- T: trailing comment after code -------------------------------------------------
    def test_t1_trailing_comment_after_code_changed(self) -> None:
        before = "const K: i32 = 1; // old\n"
        after = "const K: i32 = 1; // new and longer\n"
        self.assert_undetermined_even_acked(doc(before, TEST_BASE), doc(after, TEST_REANCHORED))

    # -- M: comment inside the macro_rules! template --------------------------------------
    def test_m1_comment_inside_macro_template_changed(self) -> None:
        after = doc("", TEST_REANCHORED).replace("// template comment", "// changed template comment")
        self.assert_undetermined_even_acked(doc("", TEST_BASE), after)


if __name__ == "__main__":
    unittest.main()
