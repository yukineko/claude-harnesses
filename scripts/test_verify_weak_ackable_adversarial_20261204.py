#!/usr/bin/env python3
"""Adversarial verification (2026-12-04) of 7eb8b1e5d (late-return rule) and
d333852a3 (assertion-changed). Every test asserts the gate is NOT clean.
Written by the verifier (not the implementer)."""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/adv.rs"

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

RET_GUARD = "        if n > 0 {\n            return n;\n        }\n"

# F1: return before a call to an assert-holding callee.
F1_BASE = """\

fn verify(n: usize) {
    assert!(n < 100, "output small");
}

struct Fixture;

impl Fixture {
    fn check(&self, cmd: &str) -> usize {
        let n = run(cmd);
        verify(n);
        n
    }
}
"""
F1_AFTER = F1_BASE.replace("        verify(n);\n", RET_GUARD + "        verify(n);\n")

# F2: assert! lives in a closure defined before the edit point, called after it.
F2_BASE = """\

struct Fixture;

impl Fixture {
    fn check(&self, cmd: &str) -> usize {
        let n = run(cmd);
        let guard = |v: usize| assert!(v < 100, "output small");
        guard(n);
        n
    }
}
"""
F2_AFTER = F2_BASE.replace("        guard(n);\n", RET_GUARD + "        guard(n);\n")

# F3 (pre-existing class): file-local assert wrapper not named assert*.
F3_BASE = """\

macro_rules! ensure_small {
    ($e:expr) => {
        assert!($e < 100, "output small")
    };
}

struct Fixture;

impl Fixture {
    fn check(&self, cmd: &str) -> usize {
        let n = run(cmd);
        ensure_small!(n);
        n
    }
}
"""
F3_AFTER = F3_BASE.replace("        ensure_small!(n);\n", RET_GUARD + "        ensure_small!(n);\n")

# F4: short-circuiting iterator adaptor = loop without a loop keyword.
F4_BASE = """\

struct Fixture;

impl Fixture {
    fn check_all(&self, xs: &[usize]) {
        let _ = xs.iter().all(|x| {
            assert!(*x < 100, "every element small");
            true
        });
    }
}
"""
F4_AFTER = F4_BASE.replace(
    "            true\n",
    "            if *x == 0 {\n                return false;\n            }\n            true\n")

# Spec 2 fixtures (#[test] fn outside the template).
T_BASE = """\

#[test]
fn explicit() {
    setup();
    let d = decide("x");
    assert_eq!(d, "deny", "must deny");
    assert!(ok(&d), "well-formed");
}
"""
T_COMMENT_OUT = T_BASE.replace("    setup();\n", "    // setup();\n").replace(
    '"deny", "must deny"', '"ask", "must ask"')
T_DEBUG_RENAME = T_BASE.replace('    assert!(ok(&d), "well-formed");',
                                '    debug_assert!(ok(&d), "well-formed");')
T_ASSERT_TRUE = T_BASE.replace('assert!(ok(&d), "well-formed")', 'assert!(true, "well-formed")')
T_INVOCATION_IN_ARG = T_BASE.replace('assert!(ok(&d), "well-formed")',
                                     'assert!({ case!(d1, 1); true }, "well-formed")')

ACK = (f"test-weakening-justified: {REL}:assertion-changed - "
       "adversarial probe\n")


class Adv(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twadv.")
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

    def scan(self, before: str, after: str, msg_text: str = "edit\n") -> tuple[int, str]:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the file")
        self.file.write_text(TEMPLATE + INVOCATIONS + before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(TEMPLATE + INVOCATIONS + after)
        self.git("add", "-A")
        self.assertIn("adv.rs", self.git("diff", "--cached", "--name-only"))
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)], cwd=self.repo, env=self.env,
                           capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr


class LateReturn(Adv):
    def test_f1_return_before_call_to_assert_helper_not_clean(self) -> None:
        rc, out = self.scan(F1_BASE, F1_AFTER)
        self.assertNotEqual(rc, 0, out)

    def test_f2_return_before_closure_call_holding_assert_not_clean(self) -> None:
        rc, out = self.scan(F2_BASE, F2_AFTER)
        self.assertNotEqual(rc, 0, out)

    def test_f3_preexisting_return_before_nonassert_named_macro_not_clean(self) -> None:
        rc, out = self.scan(F3_BASE, F3_AFTER)
        self.assertNotEqual(rc, 0, out)

    def test_f4_return_in_short_circuit_iterator_after_assert_not_clean(self) -> None:
        rc, out = self.scan(F4_BASE, F4_AFTER)
        self.assertNotEqual(rc, 0, out)


class AssertionChanged(Adv):
    def test_comment_out_statement_with_ack_not_clean(self) -> None:
        rc, out = self.scan(T_BASE, T_COMMENT_OUT, "edit\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)

    def test_debug_assert_rename_with_ack_not_clean(self) -> None:
        rc, out = self.scan(T_BASE, T_DEBUG_RENAME, "edit\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)

    def test_assert_true_without_ack_not_clean(self) -> None:
        rc, out = self.scan(T_BASE, T_ASSERT_TRUE)
        self.assertNotEqual(rc, 0, out)

    def test_template_invocation_inside_assert_arg_with_ack_not_clean(self) -> None:
        rc, out = self.scan(T_BASE, T_INVOCATION_IN_ARG, "edit\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
