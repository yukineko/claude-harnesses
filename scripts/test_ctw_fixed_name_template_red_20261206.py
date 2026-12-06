#!/usr/bin/env python3
"""Standalone RED for a gap that exists on main (to be filed in the backlog).

A macro_rules! template whose generated test has a FIXED fn name (`fn g()`,
not `fn $name`) never engages the macro const-cut machinery; the file takes the
ordinary path. A const reached only through an imported macro's expansion
(`use foo::check;` ... `$assert!()` with `t!(check)`) is then weakened
(5 -> 0) and the gate does not block.

Contract: the gate must BLOCK (rc != 0).
"""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

_SRC = Path(__file__).resolve().parent / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes_fixed", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)


class FixedNameTemplate(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git
    base_then_head = _m.MacroExpandSafeShapes.base_then_head

    def test_fixed_name_template_const_reach_blocks(self) -> None:
        d = chr(36)
        body = ("use foo::check;\n\n"
                "macro_rules! t {\n    (" + d + "assert:ident) => {\n        #[test]\n"
                "        fn g() {\n            " + d + "assert!()\n        }\n    };\n}\n\n"
                "t!(check);\n")
        const = "const MIN: usize = {};\n\n"
        rc, out = self.base_then_head(const.format(0) + body, const.format(5) + body)
        self.assertNotEqual(rc, 0, f"fixed-name: output={out!r}")


if __name__ == "__main__":
    unittest.main()
