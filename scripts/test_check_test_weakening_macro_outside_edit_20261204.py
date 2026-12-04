#!/usr/bin/env python3
"""RED repro (2026-12-04): check-test-weakening returns UNDETERMINED (exit 2)
for ANY staged change to a file that has `#[test]` inside a `macro_rules!`
template and exists at the base, even when the change is outside the macro and
the macro text + invocation list are byte-identical. Gate output (verbatim):

  check-test-weakening: undetermined -- crates/blastguard/tests/subagent_heredoc_fp_20261108.rs: #[test] inside a macro_rules! template in a file that exists at the base -- the change is not one of the proven-safe shapes (invocation counting included), so removed generated tests cannot be ruled out

Triggers (diff: /Users/yuki/.claude/jobs/7ee2c7d1/tmp/ask_erad_macro_file.patch):
  1. 4 lines added inside a non-macro `impl Fixture { fn decision(..) }` body.
  2. a pure rustfmt re-wrap of a non-macro assert_eq! call.

Cases 1-2 (RED today): must be clean (rc 0, not undetermined).
Cases 3-4 (GREEN today, guards): must stay non-clean.
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"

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
INVOCATIONS = ["case!(a, 1);\n", "case!(b, 1);\n", "case!(c, 1);\n"]

HELPER_BASE = """\

struct Fixture;

impl Fixture {
    fn decision(&self, r: String) -> (String, String) {
        let d = String::from("deny");
        (d, r)
    }
}

"""
HELPER_ADDED = """\

struct Fixture;

impl Fixture {
    fn decision(&self, r: String) -> (String, String) {
        let d = String::from("deny");
        // re-anchored: outside the macro
        if r.contains("former Ask") {
            return ("ask".to_string(), r);
        }
        (d, r)
    }
}

"""

PLAIN_BASE = """\

#[test]
fn plain_test() {
    let (d, r) = (1, 2);
    assert_eq!(d, 1, "(subagent={}) must be Ask (deny in a subagent), reason {:?}", d, r);
}
"""
PLAIN_REWRAPPED = """\

#[test]
fn plain_test() {
    let (d, r) = (1, 2);
    assert_eq!(
        d, 1,
        "(subagent={}) must be Ask (deny in a subagent), reason {:?}",
        d, r
    );
}
"""


class MacroOutsideEdit(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twout.")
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
        self.file = self.repo / "crates" / "c" / "tests" / "macro_outside.rs"

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, before: str, after: str) -> tuple[int, str]:
        self.file.write_text(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("macro_outside.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("edit outside the macro\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def assert_clean(self, rc: int, out: str) -> None:
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 0, out)

    @staticmethod
    def doc(helper: str, tests: str = "", invocations: list[str] | None = None,
            template: str = TEMPLATE) -> str:
        inv = INVOCATIONS if invocations is None else invocations
        return template + "".join(inv) + helper + tests


class OutsideEdits(MacroOutsideEdit):
    def test_red_lines_added_inside_nonmacro_fn_body_is_clean(self) -> None:
        base = self.doc(HELPER_BASE)
        after = self.doc(HELPER_ADDED)
        self.assertTrue(base.startswith(TEMPLATE + "".join(INVOCATIONS)))
        self.assertTrue(after.startswith(TEMPLATE + "".join(INVOCATIONS)),
                        "anti-vacuity: macro + invocations byte-identical")
        rc, out = self.scan(base, after)
        self.assert_clean(rc, out)

    def test_red_whitespace_rewrap_of_nonmacro_assert_is_clean(self) -> None:
        rc, out = self.scan(self.doc(HELPER_BASE, PLAIN_BASE),
                            self.doc(HELPER_BASE, PLAIN_REWRAPPED))
        self.assert_clean(rc, out)


class Guards(MacroOutsideEdit):
    def test_guard_removing_one_macro_invocation_stays_non_clean(self) -> None:
        rc, out = self.scan(self.doc(HELPER_BASE),
                            self.doc(HELPER_BASE, invocations=INVOCATIONS[:-1]))
        self.assertNotEqual(rc, 0, out)

    def test_guard_dropping_assertion_inside_macro_body_stays_non_clean(self) -> None:
        weakened = TEMPLATE.replace("            assert_ne!($v, 2);\n", "")
        self.assertNotEqual(weakened, TEMPLATE, "anti-vacuity: assertion removed")
        rc, out = self.scan(self.doc(HELPER_BASE),
                            self.doc(HELPER_BASE, template=weakened))
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
