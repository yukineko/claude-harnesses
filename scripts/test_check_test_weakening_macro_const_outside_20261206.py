#!/usr/bin/env python3
"""RED repro: a multi-line `const` fixture edited OUTSIDE every `macro_rules!`
template, read only by a plain helper fn / plain #[test] and referenced by no
template or invocation, is refused by check-test-weakening:

    check-test-weakening: undetermined -- crates/hostaudit/tests/deps_p2_lockfiles.rs:
    #[test] inside a macro_rules! template in a file that exists at the base -- the
    change is not one of the proven-safe shapes (invocation counting included), so
    removed generated tests cannot be ruled out

Cause: weakening_macro_expand.expand_or_untouched_is_safe only tolerates
SINGLE-LINE const/static edits whose name occurs exactly once in the file.

Contract (exit codes 0 clean / 1 violation / 2 undetermined):
  G1 multi-line const (continuation string -> raw string), used only by a plain
     helper and plain test, templates + invocations untouched   -> rc 0 (RED today)
  G2 control: const referenced in a template body              -> rc != 0
  G3 control: const reached via a fn the template calls        -> rc != 0
  G4 control: const reached via another const the template uses -> rc != 0
  G5 control: const named in an invocation argument            -> rc != 0
  G6 control: multi-line const edit plus an attribute-bearing / extra edit to a
     plain test (not only the const)                           -> rc != 0
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

_SRC = Path(__file__).resolve().parent / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)

TEMPLATE = _m.TEMPLATE
INVOCATIONS = "".join(_m.INVOCATIONS)

FIX_BASE = 'const FIX: &str = "a\\n\\\nb";\n\n'
FIX_HEAD = 'const FIX: &str = r#"a\nb"#;\n\n'
USER = ("fn env() -> usize {\n    FIX.len()\n}\n\n"
        "#[test]\nfn plain_user() {\n    assert_eq!(env(), 3);\n}\n\n")


class MacroConstOutside(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git
    base_then_head = _m.MacroExpandSafeShapes.base_then_head

    def _pair(self, tmpl: str, inv: str, user: str = USER):
        return (FIX_BASE + user + tmpl + inv, FIX_HEAD + user + tmpl + inv)

    def test_g1_multiline_const_read_only_by_plain_tests_is_clean(self) -> None:
        base, head = self._pair(TEMPLATE, INVOCATIONS)
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"G1: output={out!r}")

    def test_g2_const_referenced_in_template_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert_eq!(FIX.len(), $v);")
        base, head = self._pair(tmpl, INVOCATIONS)
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"G2: output={out!r}")

    def test_g3_const_reached_via_fn_called_by_template_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert_eq!(env(), $v);")
        base, head = self._pair(tmpl, INVOCATIONS)
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"G3: output={out!r}")

    def test_g4_const_reached_via_other_const_used_by_template_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "assert_eq!(ALIAS.len(), $v);")
        user = USER + "const ALIAS: &str = FIX;\n\n"
        base, head = self._pair(tmpl, INVOCATIONS, user)
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"G4: output={out!r}")

    def test_g5_const_named_in_invocation_argument_blocks(self) -> None:
        inv = "case!(a, FIX.len());\n" + "".join(_m.INVOCATIONS[1:])
        base, head = self._pair(TEMPLATE, inv)
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"G5: output={out!r}")

    def test_g6_const_edit_plus_plain_test_body_change_blocks(self) -> None:
        base, head = self._pair(TEMPLATE, INVOCATIONS)
        head = head.replace("assert_eq!(env(), 3);", "assert!(env() > 0);")
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"G6: output={out!r}")


if __name__ == "__main__":
    unittest.main()
