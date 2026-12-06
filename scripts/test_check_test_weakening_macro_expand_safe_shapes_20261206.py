#!/usr/bin/env python3
"""RED repro (user ruling 2026-12-06): check-test-weakening refuses every change to a
file that has `#[test]` inside a `macro_rules!` template and exists at the base.
Observed verbatim:

    check-test-weakening: undetermined -- crates/hostaudit/tests/deps_p2_lockfiles.rs:
    #[test] inside a macro_rules! template in a file that exists at the base -- the
    change is not one of the proven-safe shapes (invocation counting included), so
    removed generated tests cannot be ruled out

Even a commit that only expands the macro into identically named plain `#[test]`
fns with the same assertions is refused.

Contract (temp git repos, exit codes 0 clean / 1 violation / 2 undetermined):
  A  base: template + 3 invocations (a, b, c). head: template removed, each
     invocation expanded to a plain #[test] fn of the same name and the same
     assertion body.                                          -> rc 0  (RED today)
  B  base macro unchanged; head adds a new plain #[test] fn and edits a non-test
     const elsewhere (template and invocations byte-identical). -> rc 0  (RED today)
  C  head expands only 2 of the 3 invocations (generated test `c` disappears)
                                                              -> rc != 0 (control)
  D  head changes an assertion inside the template            -> rc != 0 (control)
  E  head adds a new macro invocation                         -> rc 0
Undeterminable shapes must stay blocking (CLAUDE.md section 3), so C and D must
remain non-zero after the fix.

Repro: python3 -m pytest scripts/test_check_test_weakening_macro_expand_safe_shapes_20261206.py
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"

CONST_BASE = "const LIMIT: u32 = 1;\n\n"
CONST_HEAD = "const LIMIT: u32 = 2;\n\n"

TEMPLATE = """\
macro_rules! case {
    ($name:ident, $v:expr) => {
        #[test]
        fn $name() {
            assert_eq!($v, 1);
        }
    };
}

"""
TEMPLATE_WEAKENED = TEMPLATE.replace("assert_eq!($v, 1);", "assert!($v >= 0);")
INVOCATIONS = ["case!(a, 1);\n", "case!(b, 1);\n", "case!(c, 1);\n"]


def plain(name: str) -> str:
    return f"#[test]\nfn {name}() {{\n    assert_eq!(1, 1);\n}}\n\n"


# Same names, same assertion body as template expanded with $v = 1.
PLAIN = {n: plain(n) for n in "abc"}
BASE = CONST_BASE + TEMPLATE + "".join(INVOCATIONS)


class MacroExpandSafeShapes(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twmacroexp.")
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
        self.file = self.repo / "crates" / "c" / "tests" / "macro_expand.rs"

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def base_then_head(self, head: str, base: str = BASE) -> tuple[int, str]:
        self.file.write_text(base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.assertNotEqual(head, base,"anti-vacuity: head differs from base")
        self.file.write_text(head)
        self.git("add", "-A")
        self.assertIn("macro_expand.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("change macro tests\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def test_a_full_expansion_to_identical_plain_tests_is_clean(self) -> None:
        rc, out = self.base_then_head(CONST_BASE + "".join(PLAIN[n] for n in "abc"))
        self.assertEqual(rc, 0, f"A: identical plain expansion must be clean; output={out!r}")

    def test_b_new_plain_test_and_const_edit_with_macro_untouched_is_clean(self) -> None:
        head = (CONST_HEAD + TEMPLATE + "".join(INVOCATIONS) + "\n" + plain("d"))
        rc, out = self.base_then_head(head)
        self.assertEqual(rc, 0, f"B: output={out!r}")

    def test_c_expanding_only_two_of_three_invocations_blocks(self) -> None:
        rc, out = self.base_then_head(CONST_BASE + PLAIN["a"] + PLAIN["b"])
        self.assertIn(rc, (1, 2), f"C: lost generated test c must block; output={out!r}")

    def test_d_template_assertion_change_blocks(self) -> None:
        rc, out = self.base_then_head(CONST_BASE + TEMPLATE_WEAKENED + "".join(INVOCATIONS))
        self.assertIn(rc, (1, 2), f"D: weakened template assertion must block; output={out!r}")

    def test_e_added_macro_invocation_is_clean(self) -> None:
        rc, out = self.base_then_head(BASE + "case!(d, 1);\n")
        self.assertEqual(rc, 0, f"E: output={out!r}")

    # ---- fail-open probes found by the verifier (user ruling 2026-12-06): only provably
    # safe shapes may pass; everything below must block (rc != 0).

    def _blocks(self, label: str, head: str, base: str) -> None:
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"{label}: must block; output={out!r}")

    def test_f1a_expansion_into_existing_dead_cfg_mod_blocks(self) -> None:
        dead_open = "#[cfg(any())]\nmod dead {\n"
        base = BASE + dead_open + "}\n"
        head = CONST_BASE + dead_open + "".join(PLAIN[n] for n in "abc") + "}\n"
        self._blocks("F1a", head, base)

    def test_f1b_expansion_into_existing_helper_fn_body_blocks(self) -> None:
        base = BASE + "fn helper() {\n}\n"
        head = CONST_BASE + "fn helper() {\n" + "".join(PLAIN[n] for n in "abc") + "}\n"
        self._blocks("F1b", head, base)

    def test_f1c_b_shape_invocation_moved_into_dead_cfg_mod_blocks(self) -> None:
        base = BASE + "#[cfg(any())]\nmod dead {\n}\n"
        head = (CONST_BASE + TEMPLATE + INVOCATIONS[0] + INVOCATIONS[1]
                + "#[cfg(any())]\nmod dead {\n" + INVOCATIONS[2] + "}\n")
        self._blocks("F1c", head, base)

    def test_f2_expansion_also_deleting_existing_plain_test_blocks(self) -> None:
        other = "#[test]\nfn other() {\n    assert!(important());\n}\n\n"
        base = BASE + other
        head = CONST_BASE + "".join(PLAIN[n] for n in "abc")
        self._blocks("F2", head, base)

    def test_f3a_b_shape_const_used_by_template_assertion_changed_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert_eq!($v, LIMIT);")
        base = CONST_BASE + tmpl + "".join(INVOCATIONS)
        head = CONST_HEAD + tmpl + "".join(INVOCATIONS) + "\n" + plain("d")
        self._blocks("F3a", head, base)

    def test_f3b_b_shape_use_swapped_real_to_fake_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert!(check($v));")
        body = tmpl + "".join(INVOCATIONS)
        base = "use crate::real::check;\n\n" + body
        head = "use crate::fake::check;\n\n" + body + "\n" + plain("d")
        self._blocks("F3b", head, base)

    def test_f4_b_shape_helper_fn_body_used_by_tests_weakened_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert!(helper($v));")
        body = tmpl + "".join(INVOCATIONS)
        base = "fn helper(x: u32) -> bool {\n    x == 1\n}\n\n" + body
        head = "fn helper(x: u32) -> bool {\n    true\n}\n\n" + body + "\n" + plain("d")
        self._blocks("F4", head, base)

    def test_f5_expansion_changing_meaning_by_macro_hygiene_blocks(self) -> None:
        # The macro's own `let x` is hygienic: the invocation's `x` is the module const
        # (7), not the template's local (5). Textual expansion makes both the local.
        tmpl = ("macro_rules! case {\n    ($name:ident, $v:expr) => {\n"
                "        #[test]\n        fn $name() {\n            let x = 5;\n"
                "            assert_eq!($v, x);\n        }\n    };\n}\n\n")
        pre = "#[allow(non_upper_case_globals)]\nconst x: u32 = 7;\n\n"
        base = pre + tmpl + "case!(a, x);\n"
        head = pre + ("#[test]\nfn a() {\n    let x = 5;\n    assert_eq!(x, x);\n}\n")
        self._blocks("F5", head, base)

    # ---- string-literal-only edits: the "rest" diff runs on masked text, which blanks
    # string/char literals, so a literal-only change must not be invisible.

    def test_f3c_b_shape_referenced_str_const_value_changed_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", 'assert!("x".contains(NEEDLE));')
        body = tmpl + "".join(INVOCATIONS)
        base = 'const NEEDLE: &str = "x";\n\n' + body
        head = 'const NEEDLE: &str = "";\n\n' + body
        self._blocks("F3c", head, base)

    def test_f3d_b_shape_helper_fn_string_literal_only_changed_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert_eq!(out($v), expected());")
        body = tmpl + "".join(INVOCATIONS)
        base = "fn expected() -> &'static str {\n    \"error: x\"\n}\n\n" + body
        head = "fn expected() -> &'static str {\n    \"\"\n}\n\n" + body
        self._blocks("F3d", head, base)

    def test_f3e_b_shape_unreferenced_str_const_value_changed_is_clean(self) -> None:
        # Guard: same shape as F3c but NEEDLE is referenced nowhere (the template
        # asserts assert_eq!($v, 1)), exactly like B's unreferenced u32 const.
        body = TEMPLATE + "".join(INVOCATIONS)
        base = 'const NEEDLE: &str = "x";\n\n' + body
        head = 'const NEEDLE: &str = "";\n\n' + body
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"F3e: unreferenced const value edit is clean; output={out!r}")


if __name__ == "__main__":
    unittest.main()
