#!/usr/bin/env python3
"""Standalone RED for a gap that already exists on main (to be filed in the backlog).

The macro expansion comparison normalizes the raw text by tokenizing it and
dropping whitespace, including the newline that ends a `//` comment. So the
expansion of a template body `{ // note\\n assert!(ok($v)); }` and a HEAD test
`{ // note assert!(ok(1));\\n}` normalize the same, even though in the HEAD test
the assert is commented out and no longer runs.

Contract: the gate must BLOCK (rc != 0).
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

_SRC = Path(__file__).resolve().parent / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes_norm", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)


class NormLineComment(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git
    base_then_head = _m.MacroExpandSafeShapes.base_then_head

    def test_line_comment_swallowing_assert_after_expansion_blocks(self) -> None:
        d = chr(36)
        helper = "fn ok(x: i32) -> bool { x > 0 }\n\n"
        base = (helper
                + "macro_rules! t { (" + d + "name:ident, " + d + "v:expr) => { #[test] "
                "fn " + d + "name() { // note\n assert!(ok(" + d + "v)); } }; }\n\n"
                "t!(a, 1);\nt!(b, 2);\n")
        head = (helper
                + "#[test] fn a() { // note assert!(ok(1));\n}\n\n"
                "#[test] fn b() { // note\n assert!(ok(2)); }\n")
        self.assertIn("// note assert!(ok(1));\n}", head)
        rc, out = self.base_then_head(head, base)
        self.assertNotEqual(rc, 0, f"norm-line-comment: output={out!r}")


if __name__ == "__main__":
    unittest.main()
