#!/usr/bin/env python3
"""RED repro (2026-12-04): check-test-weakening returns UNDETERMINED (exit 2) for an
edit to a NON-test helper fn whose body already holds assert-family macros, in a file
with `#[test]` inside a `macro_rules!` template. Observed on
crates/blastguard/tests/subagent_heredoc_fp_20261108.rs (branch ask-eradication):
4 lines inserted before the final `(d, r)` of `impl Fixture { fn decision(..) }`.

Gate output (verbatim):
  check-test-weakening: undetermined -- <path>: #[test] inside a macro_rules! template in a file that exists at the base -- the change is not one of the proven-safe shapes (invocation counting included), so removed generated tests cannot be ruled out

Spec for the new proven-safe shape (scripts/weakening_callassert.py
`outside_macro_edit_is_safe`): templates + invocations unchanged, whole file seen,
attribute counts equal, fn heads identical and ordered, text outside fn bodies
identical, and a changed body of an attribute-free fn is safe when its sequence of
assert-family invocations is byte-identical before/after and the changed text holds no
assert-family macro, no attribute, no macro_rules/macro_use, and is bracket-balanced.

Positive (RED today): must be clean (rc 0, not undetermined).
Controls (GREEN today): a non-assert statement edit in an assert-holding helper is
already clean. Negatives (GREEN today, guards): must stay non-clean (rc != 0).

Out of scope, observed on main (backlog material): three candidate negatives were
observed CLEAN (rc 0, "no unacknowledged test weakening.") on main via the existing
fn_body_edit_is_safe shape (weakening_macro_fnbody.py): reordering two asserts in a
helper, wrapping an assert in `if false { ... }` (text identical, now dead), and a
non-assert edit inside a `#[test]` fn that holds asserts. This is the documented
count/shape-based limit (dead code and in-place weakening are not seen); they are NOT
asserted here.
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
    fn decision(&self, cmd: &str) -> (String, String) {
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(0), "gate must exit 0 for {}", cmd);
        let d = String::from("deny");
        let r = String::from("reason");
        (d, r)
    }
}

"""
# Real-case shape: early-return block inserted just before the final `(d, r)`.
HELPER_INSERTED = """\

struct Fixture;

impl Fixture {
    fn decision(&self, cmd: &str) -> (String, String) {
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(0), "gate must exit 0 for {}", cmd);
        let d = String::from("deny");
        let r = String::from("reason");
        // re-anchored: ruling 2026-12-04 Ask eradication (a marked deny is the detector's Ask)
        if r.contains("former Ask, denied for autonomous operation") {
            return ("ask".to_string(), r);
        }
        (d, r)
    }
}

"""
# Real-case shape of Fixture::decision (subagent_heredoc_fp_20261108.rs): closures in
# method chains, a multi-line assert_eq!, an existing early return, then `(d, r)`.
REAL_BASE = """\

struct Fixture;

impl Fixture {
    fn decision(&self, command: &str, subagent: bool) -> (String, String) {
        let out = run_bounded(command, subagent);
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        if out.trim().is_empty() {
            return ("allow".to_string(), String::new());
        }
        let v = serde_json::from_str::<serde_json::Value>(out.trim())
            .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {out}"));
        let d = v
            .pointer("/hookSpecificOutput/permissionDecision")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| panic!("no permissionDecision in {out}"));
        let r = v
            .pointer("/hookSpecificOutput/permissionDecisionReason")
            .map(|v| v.to_owned())
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        (d, r)
    }
}

"""
REAL_INSERTED = REAL_BASE.replace(
    "        (d, r)\n",
    "        // re-anchored: ruling 2026-12-04 Ask eradication (a marked deny is the detector's Ask)\n"
    '        if r.contains("former Ask, denied for autonomous operation") {\n'
    '            return ("ask".to_string(), r);\n'
    "        }\n"
    "        (d, r)\n")
# Same shape, but the return goes INSIDE a closure body (no insertion-point return).
REAL_RETURN_IN_CLOSURE = REAL_BASE.replace(
    "            .map(|v| v.to_owned())\n",
    "            .map(|v| {\n"
    "                if v.is_empty() {\n"
    "                    return v;\n"
    "                }\n"
    "                v.to_owned()\n"
    "            })\n")

# Non-assert statement changed in a helper that holds assert! calls.
HELPER2_BASE = """\

struct Fixture;

impl Fixture {
    fn check(&self, cmd: &str) -> usize {
        let out = run(cmd);
        assert!(out.status.success(), "must succeed");
        let n = out.stdout.len();
        assert!(n < 100, "output small");
        n
    }
}

"""
HELPER2_EDITED = HELPER2_BASE.replace("let n = out.stdout.len();",
                                      "let n = out.stdout.len() + 1;")

# ---- negatives -------------------------------------------------------------
HELPER_ASSERT_REMOVED = HELPER_BASE.replace(
    '        assert_eq!(out.status.code(), Some(0), "gate must exit 0 for {}", cmd);\n', "")
HELPER_ASSERT_ARG_CHANGED = HELPER_BASE.replace("Some(0)", "Some(1)")
HELPER_ASSERT_MSG_CHANGED = HELPER_BASE.replace("gate must exit 0", "anything goes")

# Spec (ruling 2026-12-04): an inserted `return` in an attribute-free fn is safe only
# when (i) every assert-family macro of the fn body precedes the insertion point and
# (ii) the fn body holds no for/while/loop. Everything else stays non-clean.
# (A) return inserted BEFORE the assert_eq! (it can skip the assert).
HELPER_RETURN_BEFORE_ASSERT = HELPER_BASE.replace(
    '        assert_eq!(out.status.code(), Some(0), "gate must exit 0 for {}", cmd);\n',
    '        if cmd.is_empty() {\n'
    '            return ("ask".to_string(), String::new());\n'
    '        }\n'
    '        assert_eq!(out.status.code(), Some(0), "gate must exit 0 for {}", cmd);\n')

# (B) return inserted after the assert INSIDE a for loop body: iteration 0 can return
# before iteration 1's assert runs.
HELPER_FOR_BASE = """\

struct Fixture;

impl Fixture {
    fn each(&self, cmds: &[&str]) -> usize {
        let mut n = 0;
        for c in cmds {
            let out = run(c);
            assert!(out.status.success(), "must succeed for {}", c);
            n += 1;
        }
        n
    }
}

"""
HELPER_FOR_RETURN_AFTER_ASSERT = HELPER_FOR_BASE.replace(
    "            n += 1;\n",
    "            if n > 0 {\n"
    "                return n;\n"
    "            }\n"
    "            n += 1;\n")

# (C) assert-free `loop` followed by an assert; return inserted inside the loop.
HELPER_LOOP_BASE = """\

struct Fixture;

impl Fixture {
    fn wait(&self, cmd: &str) -> usize {
        let mut tries = 0;
        loop {
            tries += 1;
            if ready(cmd) {
                break;
            }
        }
        assert!(tries < 100, "ready in time");
        tries
    }
}

"""
HELPER_LOOP_RETURN_IN_LOOP = HELPER_LOOP_BASE.replace(
    "            tries += 1;\n",
    "            tries += 1;\n"
    "            if tries > 3 {\n"
    "                return tries;\n"
    "            }\n")


class AssertHelper(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twah.")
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
        self.file = self.repo / "crates" / "c" / "tests" / "assert_helper.rs"

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, before: str, after: str) -> tuple[int, str]:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the file")
        self.file.write_text(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("assert_helper.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("edit a helper\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def assert_clean(self, rc: int, out: str) -> None:
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 0, out)

    @staticmethod
    def doc(helper: str, tests: str = "", template: str = TEMPLATE) -> str:
        return template + "".join(INVOCATIONS) + helper + tests


class Positives(AssertHelper):
    def test_red_early_return_inserted_in_helper_with_assert_eq_is_clean(self) -> None:
        base, after = self.doc(HELPER_BASE), self.doc(HELPER_INSERTED)
        self.assertTrue(after.startswith(TEMPLATE + "".join(INVOCATIONS)),
                        "anti-vacuity: macro + invocations byte-identical")
        self.assertIn("assert_eq!(out.status.code(), Some(0)", after)
        rc, out = self.scan(base, after)
        self.assert_clean(rc, out)

    def test_red_real_decision_shape_closures_chain_early_return_is_clean(self) -> None:
        self.assertNotEqual(REAL_INSERTED, REAL_BASE, "anti-vacuity")
        self.assertIn("|e| panic!", REAL_INSERTED)
        rc, out = self.scan(self.doc(REAL_BASE), self.doc(REAL_INSERTED))
        self.assert_clean(rc, out)


class Controls(AssertHelper):
    def test_control_nonassert_statement_changed_in_helper_with_asserts_is_clean(self) -> None:
        # Already GREEN on main (not RED): kept so the new shape cannot regress it.
        rc, out = self.scan(self.doc(HELPER2_BASE), self.doc(HELPER2_EDITED))
        self.assert_clean(rc, out)


class Negatives(AssertHelper):
    def test_guard_assert_removed_stays_non_clean(self) -> None:
        rc, out = self.scan(self.doc(HELPER_BASE), self.doc(HELPER_ASSERT_REMOVED))
        self.assertNotEqual(rc, 0, out)

    def test_guard_assert_argument_changed_stays_non_clean(self) -> None:
        rc, out = self.scan(self.doc(HELPER_BASE), self.doc(HELPER_ASSERT_ARG_CHANGED))
        self.assertNotEqual(rc, 0, out)

    def test_guard_assert_message_changed_stays_non_clean(self) -> None:
        rc, out = self.scan(self.doc(HELPER_BASE), self.doc(HELPER_ASSERT_MSG_CHANGED))
        self.assertNotEqual(rc, 0, out)

    def test_guard_return_inserted_before_assert_stays_non_clean(self) -> None:
        self.assertNotEqual(HELPER_RETURN_BEFORE_ASSERT, HELPER_BASE, "anti-vacuity")
        rc, out = self.scan(self.doc(HELPER_BASE), self.doc(HELPER_RETURN_BEFORE_ASSERT))
        self.assertNotEqual(rc, 0, out)

    def test_guard_return_inside_for_loop_after_assert_stays_non_clean(self) -> None:
        self.assertNotEqual(HELPER_FOR_RETURN_AFTER_ASSERT, HELPER_FOR_BASE, "anti-vacuity")
        rc, out = self.scan(self.doc(HELPER_FOR_BASE),
                            self.doc(HELPER_FOR_RETURN_AFTER_ASSERT))
        self.assertNotEqual(rc, 0, out)

    def test_guard_return_inside_assert_free_loop_before_assert_stays_non_clean(self) -> None:
        self.assertNotEqual(HELPER_LOOP_RETURN_IN_LOOP, HELPER_LOOP_BASE, "anti-vacuity")
        rc, out = self.scan(self.doc(HELPER_LOOP_BASE),
                            self.doc(HELPER_LOOP_RETURN_IN_LOOP))
        self.assertNotEqual(rc, 0, out)

    def test_guard_return_inside_closure_in_real_shape_stays_non_clean(self) -> None:
        self.assertNotEqual(REAL_RETURN_IN_CLOSURE, REAL_BASE, "anti-vacuity")
        rc, out = self.scan(self.doc(REAL_BASE), self.doc(REAL_RETURN_IN_CLOSURE))
        self.assertNotEqual(rc, 0, out)

    def test_guard_edit_inside_macro_template_stays_non_clean(self) -> None:
        edited = TEMPLATE.replace("assert_eq!($v, 1);", "let _w = 0;\n            assert_eq!($v, 1);")
        self.assertNotEqual(edited, TEMPLATE, "anti-vacuity: template edited")
        rc, out = self.scan(self.doc(HELPER_BASE), self.doc(HELPER_BASE, template=edited))
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
