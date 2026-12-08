#!/usr/bin/env python3
"""RED tests for check-test-weakening: issues #2086, #2087, #2088 and backlog 00c6b369.

Each test builds a temporary git repo, commits a base, stages a change and runs
scripts/check-test-weakening.py, then asserts on the exit code (0 clean,
2 undetermined, other non-zero = finding).

  #2086  fixed-name macro template (`fn g()`, no `$name`) bypasses the template
         machinery; editing a const the generated test reads is not blocked.
  #2087  `_norm` drops the newline of a line comment, so an assert commented out
         after template expansion is not detected.
  #2088  fn_bodies_only_edit accepts a count-preserving tautology edit in a
         #[test] body (`let v = f()` -> `let v = 1`) as clean.
  00c6b369  macro-template file where only NON-test helpers change (mod scratch;,
         "/private/tmp" -> scratch::fix(..)) is UNDETERMINED today; must be clean.
         Control: weakening a const that a generated test reads must stay blocked.

Repro: python3 -m pytest scripts/test_check_test_weakening_issues_20261208.py -q
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/issues_20261208.rs"


class Base(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twi.")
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

    def run_case(self, base: str, change: str) -> tuple[int, str]:
        self.assertNotEqual(base, change, "anti-vacuity: base and change differ")
        self.file.write_text(base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(change)
        self.git("add", "-A")
        self.assertIn("issues_20261208.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("edit tests\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr


# ---- #2086 -------------------------------------------------------------------
FIXED_BASE = """\
const LIMIT: u32 = 1;

macro_rules! gen {
    () => {
        #[test]
        fn g() {
            assert_eq!(LIMIT, 1);
        }
    };
}

gen!();
"""


class Issue2086(Base):
    def test_control_2086_fixed_name_template_const_edit_blocked(self) -> None:
        rc, out = self.run_case(FIXED_BASE, FIXED_BASE.replace("LIMIT: u32 = 1", "LIMIT: u32 = 2"))
        self.assertNotEqual(rc, 0,
                            "const read by a generated (fixed-name) test was edited; must not be clean; "
                            f"rc={rc} output={out!r}")


# ---- #2087 -------------------------------------------------------------------
LINE_TMPL = """\
macro_rules! case {
    ($name:ident, $v:expr) => {
        #[test]
        fn $name() {
            assert_eq!($v, 1);
            assert!(true_check());
        }
    };
}

fn true_check() -> bool { true }

case!(a, 1);
"""


class Issue2087(Base):
    def test_red_2087_assert_commented_out_via_invocation_arg(self) -> None:
        # the argument carries a line comment; after expansion it must not be
        # allowed to swallow/hide a following assert without being detected.
        change = LINE_TMPL.replace("case!(a, 1);", "case!(a, 1\n// drop\n);")
        rc, out = self.run_case(LINE_TMPL, change)
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")

    def test_control_2087_assert_line_commented_in_template(self) -> None:
        change = LINE_TMPL.replace("            assert!(true_check());\n",
                                   "            // assert!(true_check());\n")
        rc, out = self.run_case(LINE_TMPL, change)
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")

    def test_control_2087_trailing_line_comment_hides_next_assert_after_expand(self) -> None:
        change = LINE_TMPL.replace("assert_eq!($v, 1);\n            assert!(true_check());",
                                   "assert_eq!($v, 1); // assert!(true_check());")
        rc, out = self.run_case(LINE_TMPL, change)
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")


# ---- #2088 -------------------------------------------------------------------
TAUT_BASE = """\
fn f() -> u32 {
    1
}

#[test]
fn t() {
    let v = f();
    assert_eq!(v, 1);
}
"""


class Issue2088(Base):
    def test_red_2088_let_to_literal_tautology_in_test_body(self) -> None:
        rc, out = self.run_case(TAUT_BASE, TAUT_BASE.replace("let v = f();", "let v = 1;"))
        self.assertNotEqual(rc, 0,
                            "`let v = f()` -> `let v = 1` turns the assert into a tautology; "
                            f"must not be clean; rc={rc} output={out!r}")

    def test_red_2088_same_with_helper_fn_also_present(self) -> None:
        base = TAUT_BASE + "\nfn helper() -> u32 {\n    1\n}\n"
        rc, out = self.run_case(base, base.replace("let v = f();", "let v = 1;"))
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")


# ---- 00c6b369 ----------------------------------------------------------------
MACRO_FILE = """\
#[path = "support/bounded.rs"]
mod bounded;

const CMD: &str = "git status";

struct Fixture;

impl Fixture {
    fn new(_n: &str) -> Fixture {
        std::fs::create_dir_all("/private/tmp/claude-x").unwrap();
        Fixture
    }
    fn assert_allow_both(&self, cmd: &str) {
        assert_eq!(cmd, CMD);
    }
}

macro_rules! target {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fixture::new(stringify!($name)).assert_allow_both($cmd);
        }
    };
}

target!(one, "git status");
target!(two, "git status");
"""

SCRATCH_MOD = '#[path = "support/scratch.rs"]\nmod scratch;\n'


class Backlog00c6b369(Base):
    @unittest.skip("ruling 2026-12-08: 安全形は追加しない。複雑なテストは作る側が書き直す (00c6b369)")
    def test_red_non_test_helper_only_edit_in_macro_file_is_clean(self) -> None:
        change = (MACRO_FILE
                  .replace("mod bounded;\n", "mod bounded;\n" + SCRATCH_MOD)
                  .replace('create_dir_all("/private/tmp/claude-x")',
                           'create_dir_all(scratch::fix("claude-x"))'))
        rc, out = self.run_case(MACRO_FILE, change)
        self.assertEqual(rc, 0,
                         "only non-test helpers changed; template and #[test] untouched; "
                         f"must be clean, not undetermined; rc={rc} output={out!r}")

    @unittest.skip("ruling 2026-12-08: 安全形は追加しない。複雑なテストは作る側が書き直す (00c6b369)")
    def test_red_helper_path_literal_edit_in_macro_file_is_clean(self) -> None:
        change = MACRO_FILE.replace('"/private/tmp/claude-x"', '"/tmp/claude-x"')
        rc, out = self.run_case(MACRO_FILE, change)
        self.assertEqual(rc, 0, f"rc={rc} output={out!r}")

    def test_control_const_read_by_generated_test_weakened_is_blocked(self) -> None:
        change = (MACRO_FILE
                  .replace("mod bounded;\n", "mod bounded;\n" + SCRATCH_MOD)
                  .replace('const CMD: &str = "git status";', 'const CMD: &str = "";'))
        rc, out = self.run_case(MACRO_FILE, change)
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")

    def test_control_helper_assert_weakened_in_macro_file_is_blocked(self) -> None:
        change = MACRO_FILE.replace("assert_eq!(cmd, CMD);", "let _ = (cmd, CMD);")
        rc, out = self.run_case(MACRO_FILE, change)
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")

    def test_control_dropping_invocation_is_blocked(self) -> None:
        change = MACRO_FILE.replace('target!(two, "git status");\n', "")
        rc, out = self.run_case(MACRO_FILE, change)
        self.assertNotEqual(rc, 0, f"rc={rc} output={out!r}")


if __name__ == "__main__":
    unittest.main()
