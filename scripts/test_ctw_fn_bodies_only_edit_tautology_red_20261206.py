#!/usr/bin/env python3
"""Standalone RED for a gap that already exists on main (to be filed in the backlog).

A count-preserving edit to a plain test body that turns its assertion into a
tautology (`let v = f();` -> `let v = 1;`, the assert unchanged) is accepted as
clean when it is accompanied by an unrelated helper edit (`other()` returns 2),
because the gate's fn_bodies_only_edit safe shape accepts the combined change.
The second test is the same edit in a file with no macro_rules! at all; it may
already be clean on main as well.

Contract: the gate must BLOCK (rc != 0) in both.
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

_SRC = Path(__file__).resolve().parent / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes_tauto", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)

OTHER_1 = "fn other() -> i32 {\n    1\n}\n\n"
OTHER_2 = "fn other() -> i32 {\n    2\n}\n\n"
F = "fn f() -> i32 {\n    1\n}\n\n"
PLAIN_BASE = "#[test]\nfn plain() {\n    let v = f();\n    assert_eq!(v, 1);\n}\n\n"
PLAIN_HEAD = PLAIN_BASE.replace("let v = f();", "let v = 1;")
INV2 = "case!(a, 1);\ncase!(b, 1);\n"


class FnBodiesOnlyTautology(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git
    base_then_head = _m.MacroExpandSafeShapes.base_then_head

    def test_count_preserving_test_body_edit_with_unrelated_helper_edit_blocks(self) -> None:
        tail = _m.TEMPLATE + INV2 + "\n"
        base = F + OTHER_1 + tail + PLAIN_BASE
        head = F + OTHER_2 + tail + PLAIN_HEAD
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"with-template: output={out!r}")

    def test_count_preserving_test_body_edit_no_template_blocks(self) -> None:
        base = F + OTHER_1 + PLAIN_BASE
        head = F + OTHER_2 + PLAIN_HEAD
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"no-template: output={out!r}")


if __name__ == "__main__":
    unittest.main()
