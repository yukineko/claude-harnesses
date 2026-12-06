#!/usr/bin/env python3
"""RED repro: editing the BODY of an ordinary plain `#[test] fn` in a file that also
holds a `macro_rules!` template with `#[test]` is refused as unackable:

    check-test-weakening: undetermined -- crates/hostaudit/tests/deps_p2_lockfiles.rs:
    #[test] inside a macro_rules! template in a file that exists at the base -- the
    change is not one of the proven-safe shapes (invocation counting included), so
    removed generated tests cannot be ruled out

A body edit of a plain test whose name the template and the invocations never
reference cannot remove or alter generated tests; the expected verdict is the
normal per-fn assertion check (ackable), not "undetermined".

Contract (exit codes 0 clean / 1 violation / 2 undetermined):
  r1  plain body edit, assertion changed, count same   -> NOT undetermined
      (clean, or an ackable finding that a justified line clears)
  r2  plain body loses its assert (1 -> 0)             -> rc 1, ackable, NOT undetermined
  r3  control: template body loses its assert          -> rc != 0
  r4  control: one invocation removed                  -> rc != 0
  r5  fail-open probe: edited code is reached by the template
      (helper called by the template / the template calls the plain test)
                                                       -> rc != 0
"""
from __future__ import annotations

import importlib.util
import re
import subprocess
import sys
import unittest
from pathlib import Path

_SRC = Path(__file__).resolve().parent / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes_plain", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)

TEMPLATE = _m.TEMPLATE
INV2 = "case!(a, 1);\ncase!(b, 1);\n"
F = "fn f() -> i32 {\n    1\n}\n\n"
PLAIN = "#[test]\nfn plain() {\n    assert_eq!(f(), 1);\n}\n\n"
PATH = "crates/c/tests/macro_expand.rs"
KINDS = ("assertion-changed", "assertion-removed", "test-removed")


class PlainBodyInTemplateFile(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git

    def run_gate(self, head: str, base: str, msg: str = "change plain test\n") -> tuple[int, str]:
        self.setUp()  # fresh temp repo per run (a branch `feat` may only be made once)
        self.file.write_text(base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.assertNotEqual(head, base, "anti-vacuity: head differs from base")
        self.file.write_text(head)
        self.git("add", "-A")
        self.assertIn("macro_expand.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text(msg)
        script = Path(__file__).resolve().parent / "check-test-weakening.py"
        r = subprocess.run([sys.executable, str(script), "--repo", str(self.repo),
                            "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def _base(self, plain: str = PLAIN, tmpl: str = TEMPLATE, inv: str = INV2,
              pre: str = F) -> str:
        return pre + tmpl + inv + "\n" + plain

    def test_r1_plain_body_assertion_changed_is_not_undetermined(self) -> None:
        base = self._base()
        head = base.replace("assert_eq!(f(), 1);\n}\n\n", "assert_eq!(f(), 2);\n}\n\n")
        rc, out = self.run_gate(head, base)
        self.assertNotEqual(rc, 2, f"r1: output={out!r}")
        self.assertNotIn("undetermined", out, f"r1: output={out!r}")
        if rc != 0:  # an ackable finding: a justified line for the printed kind clears it
            kinds = [k for k in KINDS if k in out]
            self.assertTrue(kinds, f"r1: finding names no known kind; output={out!r}")
            msg = "".join(f"test-weakening-justified: {PATH}:{k} - plain body reworked\n"
                          for k in kinds)
            rc2, out2 = self.run_gate(head, base, "change plain test\n\n" + msg)
            self.assertEqual(rc2, 0, f"r1 acked: output={out2!r}")

    def test_r2_plain_body_loses_assert_blocks_ackably(self) -> None:
        base = self._base()
        head = base.replace("    assert_eq!(f(), 1);\n}\n\n", "}\n\n")
        self.assertNotEqual(head, base)
        rc, out = self.run_gate(head, base)
        self.assertEqual(rc, 1, f"r2: want a violation (1), got rc={rc}; output={out!r}")
        self.assertNotIn("undetermined", out, f"r2: output={out!r}")

    def test_r3_template_body_assert_removed_is_not_clean(self) -> None:
        base = self._base()
        head = self._base(tmpl=TEMPLATE.replace("            assert_eq!(" + chr(36) + "v, 1);\n", ""))
        self.assertNotEqual(head, base)
        rc, out = self.run_gate(head, base)
        self.assertNotEqual(rc, 0, f"r3: output={out!r}")

    def test_r4_invocation_removed_blocks(self) -> None:
        base = self._base()
        head = self._base(inv="case!(a, 1);\n")
        rc, out = self.run_gate(head, base)
        self.assertNotEqual(rc, 0, f"r4: output={out!r}")

    def test_r5_edit_reached_by_template_is_not_clean(self) -> None:
        d = chr(36)
        # (a) a non-test helper called by the template is weakened
        helper_base = "fn plain_helper() {\n    assert_eq!(f(), 1);\n}\n\n"
        helper_head = "fn plain_helper() {\n}\n\n"
        tmpl_calls_helper = TEMPLATE.replace("assert_eq!(" + d + "v, 1);",
                                             "plain_helper();\n            assert_eq!(" + d + "v, 1);")
        # (b) the template calls the plain test by name and the plain body is weakened
        tmpl_calls_plain = TEMPLATE.replace("assert_eq!(" + d + "v, 1);",
                                            "plain();\n            assert_eq!(" + d + "v, 1);")
        cases = {
            "helper_called_by_template": (
                self._base(tmpl=tmpl_calls_helper, pre=F + helper_base),
                self._base(tmpl=tmpl_calls_helper, pre=F + helper_head)),
            "plain_test_called_by_template": (
                self._base(tmpl=tmpl_calls_plain),
                self._base(tmpl=tmpl_calls_plain).replace("    assert_eq!(f(), 1);\n}\n\n", "}\n\n")),
        }
        for kind, (base, head) in cases.items():
            with self.subTest(kind=kind):
                self.assertNotEqual(base, head)
                rc, out = self.run_gate(head, base)
                self.assertNotEqual(rc, 0, f"r5 {kind}: output={out!r}")

    # ---- regression cases for the fix (r6..r8) ----

    PLAIN_V = "#[test]\nfn plain() {\n    let v = f();\n    assert_eq!(v, 1);\n}\n\n"
    PRE_G = F + "fn g() -> i32 {\n    2\n}\n\n"

    def _vbase(self) -> str:
        return self._base(plain=self.PLAIN_V, pre=self.PRE_G)

    def test_r6_attribute_added_above_plain_is_not_clean(self) -> None:
        base = self._vbase()
        cases = {
            "cfg_any_empty": "#[test]\n#[cfg(any())]\nfn plain() {",
            "cfg_attr_ignore": "#[test]\n#[cfg_attr(all(), ignore)]\nfn plain() {",
        }
        for kind, hdr in cases.items():
            with self.subTest(kind=kind):
                head = base.replace("#[test]\nfn plain() {", hdr)
                self.assertNotEqual(head, base)
                rc, out = self.run_gate(head, base)
                self.assertNotEqual(rc, 0, f"r6 {kind}: output={out!r}")

    def test_r7_tautology_is_ackable_assertion_changed(self) -> None:
        base = self._vbase()
        head = base.replace("let v = f();", "let v = 1;")
        self.assertNotEqual(head, base)
        rc, out = self.run_gate(head, base)
        self.assertEqual(rc, 1, f"r7: output={out!r}")
        self.assertIn("assertion-changed", out, f"r7: output={out!r}")
        msg = ("change plain test\n\n"
               f"test-weakening-justified: {PATH}:assertion-changed - tautology on purpose\n")
        rc2, out2 = self.run_gate(head, base, msg)
        self.assertEqual(rc2, 0, f"r7 acked: output={out2!r}")

    def test_r8_both_assertion_and_binding_changed_blocks(self) -> None:
        base = self._vbase()
        head = base.replace("assert_eq!(v, 1);", "assert_eq!(v, 2);").replace(
            "let v = f();", "let v = g();")
        self.assertNotEqual(head, base)
        rc, out = self.run_gate(head, base)
        self.assertEqual(rc, 1, f"r8: output={out!r}")


if __name__ == "__main__":
    unittest.main()
