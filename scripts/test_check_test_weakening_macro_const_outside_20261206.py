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

    # ---- reach paths the transitive closure may miss (h1..h5) + controls ----

    def _reach(self, extra: str, body: str):
        self.setUp()  # fresh temp repo per call (subTest loops would reuse branch `feat`)
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", body)
        const = "const MIN: usize = {};\n\n"
        base = const.format(5) + extra + tmpl + INVOCATIONS
        head = const.format(0) + extra + tmpl + INVOCATIONS
        return self.base_then_head(head, base)

    def test_h0a_multiline_const_only_in_plain_test_is_clean(self) -> None:
        const = "const MIN: &str = {};\n\n"
        plain_t = "#[test]\nfn plain_a() {\n    assert_eq!(MIN.len(), 3);\n}\n\n"
        base = const.format('"a\\n\\\nb"') + plain_t + TEMPLATE + INVOCATIONS
        head = const.format('r#"a\nb"#') + plain_t + TEMPLATE + INVOCATIONS
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"h0a: output={out!r}")

    def test_h0b_const_via_plain_helper_only_plain_tests_is_clean(self) -> None:
        const = "const MIN: &str = {};\n\n"
        extra = ("fn helper() -> usize {\n    MIN.len()\n}\n\n"
                 "#[test]\nfn plain_b() {\n    assert_eq!(helper(), 3);\n}\n\n")
        base = const.format('"a\\n\\\nb"') + extra + TEMPLATE + INVOCATIONS
        head = const.format('r#"a\nb"#') + extra + TEMPLATE + INVOCATIONS
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"h0b: output={out!r}")

    def test_h1_use_alias_blocks(self) -> None:
        rc, out = self._reach("use self::MIN as M;\n\n", "assert!(M >= $v);")
        self.assertNotEqual(rc, 0, f"h1: output={out!r}")

    def test_h2_format_inline_variable_blocks(self) -> None:
        rc, out = self._reach("", 'assert!(format!("{MIN}").len() >= $v);')
        self.assertNotEqual(rc, 0, f"h2: output={out!r}")

    def test_h3_type_struct_enum_items_block(self) -> None:
        cases = {
            "type": ("type A = [u8; MIN];\n\n", "assert!(A::default().len() >= $v);"),
            "struct": ("struct B { a: [u8; MIN] }\n\n",
                       "assert!(B { a: [0; MIN] }.a.len() >= $v);"),
            "enum": ("#[repr(usize)]\nenum E { A = MIN }\n\n",
                     "assert!(E::A as usize >= $v);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"h3 {kind}: output={out!r}")

    def test_h4_trait_impl_implicit_calls_block(self) -> None:
        cases = {
            "display": ("struct X;\nimpl std::fmt::Display for X {\n"
                        "    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {\n"
                        '        write!(f, "{}", MIN)\n    }\n}\n\n',
                        "assert!(X.to_string().len() >= $v);"),
            "from": ("struct X;\nimpl From<X> for usize {\n"
                     "    fn from(_: X) -> usize {\n        MIN\n    }\n}\n\n",
                     "let n: usize = X.into(); assert!(n >= $v);"),
            "partialeq": ("struct X(usize);\nimpl PartialEq for X {\n"
                          "    fn eq(&self, o: &X) -> bool {\n"
                          "        self.0 + MIN == o.0 + MIN\n    }\n}\n\n",
                          "assert!(X(1) == X(1));"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"h4 {kind}: output={out!r}")

    def test_h5_lazy_static_blocks(self) -> None:
        extra = "lazy_static! {\n    static ref L: usize = MIN;\n}\n\n"
        rc, out = self._reach(extra, "assert!(*L >= $v);")
        self.assertNotEqual(rc, 0, f"h5: output={out!r}")

    # ---- second verifier round (i1..i4) ----

    def test_i1_template_calls_plain_test_fn_by_name_blocks(self) -> None:
        extra = ("#[test]\nfn sanity() {\n"
                 "    assert!([0u8; 8].len() >= MIN);\n}\n\n")
        rc, out = self._reach(extra, "sanity(); assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"i1: output={out!r}")

    def test_i2_out_of_file_mod_declaration_blocks(self) -> None:
        rc, out = self._reach("mod helpers;\n\n", "helpers::check(); assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"i2: output={out!r}")

    def test_i3_macro_use_or_include_blocks(self) -> None:
        cases = {
            "macro_use": ("#[macro_use]\nextern crate shared;\n\n", "assert!($v >= 0);"),
            "include": ('include!("gen_checks.rs");\n\n', "assert!($v >= 0);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"i3 {kind}: output={out!r}")

    def test_i4_p2_shape_helper_for_plain_tests_unrelated_template_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        extra = ("fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "#[test]\nfn plain_p2_a() {\n    assert_eq!(lock_text().len(), 3);\n}\n\n"
                 "#[test]\nfn plain_p2_b() {\n    assert!(lock_text().contains('a'));\n}\n\n")
        base = const.format('"a\\n\\\nb"') + extra + TEMPLATE + INVOCATIONS
        head = const.format('r#"a\nb"#') + extra + TEMPLATE + INVOCATIONS
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"i4: output={out!r}")

    # ---- third verifier round (j1..j5) ----

    def test_j1_raw_identifier_test_fn_called_by_template_blocks(self) -> None:
        extra = "#[test]\nfn r#sanity() {\n    assert!(8 >= MIN);\n}\n\n"
        rc, out = self._reach(extra, "sanity(); assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"j1: output={out!r}")

    def test_j2_raw_identifier_mod_declaration_blocks(self) -> None:
        rc, out = self._reach("mod r#helpers;\n\n", "helpers::check(); assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"j2: output={out!r}")

    def test_j3_external_macro_by_path_or_use_blocks(self) -> None:
        cases = {
            "path": ("", "shared::check_min!(); assert!($v >= 0);"),
            "use": ("use shared::check_min;\n\n", "check_min!(); assert!($v >= 0);"),
            "seq_macro": ("", "seq_macro::seq!(N in 0..3 { assert!(N >= 0); }); assert!($v >= 0);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"j3 {kind}: output={out!r}")

    def test_j4_inner_macro_use_attribute_blocks(self) -> None:
        rc, out = self._reach("#![macro_use]\n\n", "assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"j4: output={out!r}")

    def test_j5_std_and_same_file_macros_only_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        extra = ("macro_rules! local_ok {\n    () => {\n        assert_eq!(1, 1);\n    };\n}\n\n"
                 "fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "#[test]\nfn plain_p2_a() {\n    assert_eq!(lock_text().len(), 3);\n}\n\n")
        tmpl = TEMPLATE.replace(
            "assert_eq!($v, 1);",
            'assert!($v >= 0); assert_eq!(format!("{}", 1), "1"); '
            "assert_eq!(vec![1].len(), 1); local_ok!();")
        base = const.format('"a\\n\\\nb"') + extra + tmpl + INVOCATIONS
        head = const.format('r#"a\nb"#') + extra + tmpl + INVOCATIONS
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"j5: output={out!r}")

    # ---- fourth round (k1, k1b, k2): local non-template macro ----

    CHECK_MIN = ("macro_rules! check_min {\n    () => {\n"
                 "        assert!([0u8; 8].len() >= MIN);\n    };\n}\n\n")

    def test_k1_local_macro_mentioning_const_invoked_by_template_blocks(self) -> None:
        rc, out = self._reach(self.CHECK_MIN, "check_min!(); assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"k1: output={out!r}")

    def test_k1b_local_macro_via_plain_test_called_by_template_blocks(self) -> None:
        extra = self.CHECK_MIN + "#[test]\nfn sanity() {\n    check_min!();\n}\n\n"
        rc, out = self._reach(extra, "sanity(); assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"k1b: output={out!r}")

    def test_k2_local_macro_without_const_and_helper_for_plain_tests_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        extra = ("macro_rules! check_min {\n    () => {\n"
                 "        assert!([0u8; 8].len() >= 1);\n    };\n}\n\n"
                 "fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "#[test]\nfn plain_k2() {\n    assert_eq!(lock_text().len(), 3);\n}\n\n")
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "check_min!(); assert!($v >= 0);")
        base = const.format('"a\\n\\\nb"') + extra + tmpl + INVOCATIONS
        head = const.format('r#"a\nb"#') + extra + tmpl + INVOCATIONS
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"k2: output={out!r}")

    # ---- fifth round (l1..l6): allowlist evasions + serde_json json! ----

    def _whole(self, body: str):
        """MIN 5 -> 0 in a file whose whole text after the const is `body`."""
        self.setUp()
        const = "const MIN: usize = {};\n\n"
        return self.base_then_head(const.format(0) + body, const.format(5) + body)

    def test_l1_template_param_named_like_allowlisted_macro_blocks(self) -> None:
        body = ("use foo::check;\n\n"
                "macro_rules! t {\n    (\\$name:ident, \\$assert:ident) => {\n        #[test]\n"
                "        fn \\$name() {\n            \\$assert!()\n        }\n    };\n}\n\n"
                "t!(g, check);\n").replace("\\$", chr(36))
        rc, out = self._whole(body)
        self.assertNotEqual(rc, 0, f"l1: output={out!r}")

    def test_l2_imported_macro_shadowed_by_later_or_nested_def_blocks(self) -> None:
        tmpl = TEMPLATE.replace("assert_eq!($v, 1);", "check!(); assert!($v >= 0);")
        later = "macro_rules! check {\n    () => {};\n}\n"
        nested = "mod m {\n    macro_rules! check {\n        () => {};\n    }\n}\n"
        for kind, defn in {"later": later, "nested_mod": nested}.items():
            with self.subTest(kind=kind):
                rc, out = self._whole("use foo::check;\n\n" + tmpl + INVOCATIONS + "\n" + defn)
                self.assertNotEqual(rc, 0, f"l2 {kind}: output={out!r}")

    def test_l3_glob_import_or_std_alias_blocks(self) -> None:
        cases = {
            "glob": ("use foo::*;\n\n", "assert_eq!($v, 1);"),
            "std_alias": ("use foo as std;\n\n", "std::assert_eq!($v, 1);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"l3 {kind}: output={out!r}")

    def test_l4_attribute_proc_macro_blocks(self) -> None:
        cases = {
            "my_attr": ("#[my_attr]\nfn top() {}\n\n", "assert!($v >= 0);"),
            "foo_test": ("#[foo::test]\nfn ft() {\n    assert!(8 >= MIN);\n}\n\n",
                         "assert!($v >= 0);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"l4 {kind}: output={out!r}")

    def test_l5_p2_shape_with_serde_json_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        extra = ("use serde_json::{json, Value};\n\n"
                 "fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "fn doc() -> Value {\n    json!({\"a\": [1, 2], \"b\": {\"c\": null}})\n}\n\n"
                 "#[test]\nfn plain_l5_a() {\n    assert_eq!(lock_text().len(), 3);\n"
                 "    assert_eq!(doc(), json!({\"a\": [1, 2], \"b\": {\"c\": null}}));\n}\n\n"
                 "#[test]\nfn plain_l5_b() {\n    let v: Value = json!([1, 2, 3]);\n"
                 "    assert!(v.is_array());\n}\n\n")
        tmpl = TEMPLATE.replace(
            "assert_eq!($v, 1);",
            'assert_eq!($v, 1); assert_eq!(format!("{}", 1), "1"); assert_eq!(vec![1].len(), 1);')
        base = const.format('"a\\n\\\nb"') + extra + tmpl + INVOCATIONS
        head = const.format('r#"a\nb"#') + extra + tmpl + INVOCATIONS
        self.setUp()
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"l5: output={out!r}")

    def test_l6_const_written_inside_json_macro_in_template_blocks(self) -> None:
        rc, out = self._reach("use serde_json::json;\n\n",
                              "assert_eq!(json!(MIN), json!($v));")
        self.assertNotEqual(rc, 0, f"l6: output={out!r}")

    # ---- sixth round (m1..m4): imported/aliased names in the engaged path ----

    def test_m1_imported_attribute_or_derive_name_blocks(self) -> None:
        cases = {
            "use_test": ("use evil::test;\n\n#[test]\nfn plain_m1() {\n    assert!(8 >= MIN);\n}\n\n",
                         "assert!($v >= 0);"),
            "use_debug": ("use evil::Debug;\n\n#[derive(Debug)]\nstruct S;\n\n",
                          "assert!($v >= 0);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"m1 {kind}: output={out!r}")

    def test_m2_fake_serde_json_or_core_root_blocks(self) -> None:
        cases = {
            "extern_crate_serde_json": ("extern crate evil as serde_json;\n\n",
                                        "let _ = serde_json::json!{1}; assert!($v >= 0);"),
            "inline_mod_serde_json": ("mod serde_json {\n    pub use evil::json;\n}\n\n",
                                      "let _ = serde_json::json!{1}; assert!($v >= 0);"),
            "extern_crate_core": ("extern crate evil as core;\n\n",
                                  "core::assert_eq!($v, 1);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"m2 {kind}: output={out!r}")

    def test_m3_json_imported_elsewhere_then_shadowed_blocks(self) -> None:
        extra = "mod a {\n    use serde_json::json;\n}\n\nuse evil::json;\n\n"
        rc, out = self._reach(extra, "let _ = json!{1}; assert!($v >= 0);")
        self.assertNotEqual(rc, 0, f"m3: output={out!r}")

    def test_m4_p2_real_imports_tempdir_and_inner_allow_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        head_attr = "#![allow(clippy::unwrap_used)]\n\n"
        extra = ("use serde_json::{json, Value};\nuse tempfile::TempDir;\n\n"
                 "fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "fn doc() -> Value {\n    json!({\"a\": [1, 2], \"b\": {\"c\": null}})\n}\n\n"
                 "#[test]\nfn plain_m4_a() {\n    let dir = TempDir::new().unwrap();\n"
                 "    assert!(dir.path().exists());\n    assert_eq!(lock_text().len(), 3);\n"
                 "    assert_eq!(doc(), json!({\"a\": [1, 2], \"b\": {\"c\": null}}));\n}\n\n"
                 "#[test]\nfn plain_m4_b() {\n    let v: Value = json!([1, 2, 3]);\n"
                 "    assert!(v.is_array());\n}\n\n")
        tmpl = TEMPLATE.replace(
            "assert_eq!($v, 1);",
            'assert_eq!($v, 1); assert_eq!(format!("{}", 1), "1"); assert_eq!(vec![1].len(), 1);')
        base = head_attr + const.format('"a\\n\\\nb"') + extra + tmpl + INVOCATIONS
        head = head_attr + const.format('r#"a\nb"#') + extra + tmpl + INVOCATIONS
        self.setUp()
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"m4: output={out!r}")

    # ---- seventh round (m5, m6): nested use trees ----

    def test_m5_nested_use_tree_with_foreign_branch_blocks(self) -> None:
        cases = {
            "assert_eq_import": ("use ::{std::fmt, evil::assert_eq};\n\n",
                                 "assert_eq!($v, 1);"),
            "core_alias": ("use ::{std::fmt, evil as core};\n\n",
                           "core::assert_eq!($v, 1);"),
            "glob": ("use ::{std::fmt, evil::*};\n\n", "assert!($v >= 0);"),
            "derive_debug": ("use ::{std::fmt, evil::Debug};\n\n#[derive(Debug)]\nstruct S;\n\n",
                             "assert!($v >= 0);"),
            "split_use_test": ("use std::{fmt, io};\n\nuse ::{std::io, evil::test};\n\n"
                               "#[test]\nfn plain_m5() {\n    assert!(8 >= MIN);\n}\n\n",
                               "assert!($v >= 0);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"m5 {kind}: output={out!r}")

    def test_m6_std_only_nested_use_tree_p2_shape_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        extra = ("use std::{fmt, io::{self, Read}};\n\n"
                 "fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "#[test]\nfn plain_m6() {\n    assert_eq!(lock_text().len(), 3);\n}\n\n")
        base = const.format('"a\\n\\\nb"') + extra + TEMPLATE + INVOCATIONS
        head = const.format('r#"a\nb"#') + extra + TEMPLATE + INVOCATIONS
        self.setUp()
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"m6: output={out!r}")

    # ---- eighth round (m7): foreign leaf named like an allowlisted root ----

    def test_m7_foreign_leaf_named_like_allowlisted_root_blocks(self) -> None:
        cases = {
            "evil_std": ("use evil::std;\n\n", "std::assert_eq!($v, 1);"),
            "evil_core": ("use evil::core;\n\n", "core::assert_eq!($v, 1);"),
            "evil_serde_json": ("use evil::serde_json;\n\n",
                                "let _ = serde_json::json!{1}; assert!($v >= 0);"),
            "braced_evil_std": ("use {evil::std};\n\n", "std::assert_eq!($v, 1);"),
            "super_std": ("use super::std;\n\n", "std::assert_eq!($v, 1);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"m7 {kind}: output={out!r}")

    # ---- ninth round (n1..n3): $crate paths, format width capture, non-ASCII ----

    def test_n1_dollar_crate_macro_path_blocks(self) -> None:
        d = chr(36)
        cases = {
            "crate_assert_eq": ("fn out(v: usize) -> usize {\n    v\n}\n\n",
                                d + "crate::assert_eq!(out(" + d + "v), 1);"),
            "crate_check": ("", d + "crate::check!(); assert!(" + d + "v >= 0);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"n1 {kind}: output={out!r}")

    def test_n2_format_width_precision_implicit_capture_blocks(self) -> None:
        d = chr(36)
        extra = ("fn m(v: usize) -> f64 {\n    v as f64\n}\n\n"
                 "fn e(v: usize) -> f64 {\n    v as f64\n}\n\n")
        cases = {
            "precision": 'assert_eq!(format!("{:.P' + d + '}", m(' + d + 'v)), '
                         'format!("{:.P' + d + '}", e(' + d + 'v)));',
            "width": 'assert_eq!(format!("{:P' + d + '}", m(' + d + 'v)), '
                     'format!("{:P' + d + '}", e(' + d + 'v)));',
            "named_align": 'assert_eq!(format!("{x:>P' + d + '}", x = m(' + d + 'v)), '
                           'format!("{x:>P' + d + '}", x = e(' + d + 'v)));',
        }
        for kind, body in cases.items():
            with self.subTest(kind=kind):
                self.setUp()
                tmpl = TEMPLATE.replace("assert_eq!(" + d + "v, 1);", body)
                const = "const P: usize = {};\n\n"
                base = const.format(6) + extra + tmpl + INVOCATIONS
                head = const.format(1) + extra + tmpl + INVOCATIONS
                rc, out = self.base_then_head(head, base)
                self.assertNotEqual(rc, 0, f"n2 {kind}: output={out!r}")

    def test_n3_non_ascii_in_code_blocks(self) -> None:
        d = chr(36)
        cases = {
            "lrm_before_bang": ("", "evil::check‎!{} assert!(" + d + "v >= 0);"),
            "non_ascii_name": ("", "evil::äb!{} assert!(" + d + "v >= 0);"),
            "lrm_in_extern_crate": ("extern‎crate evil as std;\n\n",
                                    "std::assert_eq!(" + d + "v, 1);"),
        }
        for kind, (extra, body) in cases.items():
            with self.subTest(kind=kind):
                rc, out = self._reach(extra, body)
                self.assertNotEqual(rc, 0, f"n3 {kind}: output={out!r}")

    # ---- tenth round (o1): raw C-string desyncs the comment lexer ----

    def test_o1_raw_c_string_then_slash_slash_string_blocks(self) -> None:
        shape = (
            "const LIMIT: usize = {};\n"
            "fn out(v: usize) -> usize { v }\n"
            "macro_rules! t { (@name:ident, @v:expr) => { #[test] fn @name() { "
            "let _c = CSTR; let _s = \"//\"; assert_eq!(out(@v), LIMIT); } }; }\n"
            "t!(one, 1);\n"
        ).replace("@", chr(36))
        cases = {
            "cr_quote": r'cr"\"',
            "cr_hash": r'cr#"\"#',
            "c_nonraw_control": r'c"\\"',
        }
        for kind, cstr in cases.items():
            with self.subTest(kind=kind):
                self.setUp()
                text = shape.replace("CSTR", cstr)
                self.assertIn(cstr, text)
                rc, out = self.base_then_head(text.replace("{}", "2"),
                                              text.replace("{}", "1"))
                self.assertNotEqual(rc, 0, f"o1 {kind}: output={out!r}")

    # ---- eleventh round (p1): literal suffix hides a false raw-string opener ----

    def test_p1_literal_suffix_then_raw_string_blocks(self) -> None:
        cases = {
            "str_suffix": (r'stringify!("a"r"\"//"); assert!(LIMIT < 5);',
                           r'stringify!("b"r"\" ) \"");'),
            "int_suffix": (r'stringify!(1r"\"//"); assert!(LIMIT < 5);',
                           r'stringify!(1r"\" ) \"");'),
            "char_suffix": (r"stringify!('a'r" + r'"\"//"); assert!(LIMIT < 5);',
                            r"stringify!('b'r" + r'"\" ) \"");'),
            "br_suffix": (r'stringify!("a"br"\"//"); assert!(LIMIT < 5);',
                          r'stringify!("b"br"\" ) \"");'),
        }
        for kind, (line1, line2) in cases.items():
            with self.subTest(kind=kind):
                self.setUp()
                tmpl = TEMPLATE.replace("assert_eq!(" + chr(36) + "v, 1);", line1 + "\n" + line2)
                self.assertIn(line1, tmpl)
                self.assertIn(line2, tmpl)
                const = "const LIMIT: u32 = {};\n\n"
                rc, out = self.base_then_head(const.format(1) + tmpl + INVOCATIONS,
                                              const.format(2) + tmpl + INVOCATIONS)
                self.assertNotEqual(rc, 0, f"p1 {kind}: output={out!r}")

    # ---- twelfth round (q1): shebang / frontmatter stripped by rustc ----

    def test_q1_shebang_or_frontmatter_then_slash_slash_string_blocks(self) -> None:
        d = chr(36)
        body = ("fn out(v: usize) -> usize { let _s = \"//\"; v * LIMIT }\n"
                "const LIMIT: usize = {};\n"
                "macro_rules! t { (" + d + "name:ident, " + d + "v:expr) => { #[test] "
                "fn " + d + "name() { assert_eq!(out(" + d + "v), 1); } }; }\n"
                "t!(one, 1);\n")
        cases = {
            "shebang": '#!x"\n',
            "frontmatter": '---\n# a "\n---\n',
        }
        for kind, first in cases.items():
            with self.subTest(kind=kind):
                self.setUp()
                head = first + body.replace("{}", "2")
                base = first + body.replace("{}", "1")
                self.assertTrue(head.startswith(first))
                rc, out = self.base_then_head(head, base)
                self.assertNotEqual(rc, 0, f"q1 {kind}: output={out!r}")

    def test_q1_inner_attribute_first_line_p2_shape_is_clean(self) -> None:
        const = "const LOCK: &str = {};\n\n"
        extra = ("#![allow(dead_code)]\n\n"
                 "fn lock_text() -> String {\n    LOCK.to_string()\n}\n\n"
                 "#[test]\nfn plain_q1() {\n    assert_eq!(lock_text().len(), 3);\n}\n\n")
        # the inner attribute must stay the first line, so the const follows it
        base = extra.split("\n\n", 1)[0] + "\n\n" + const.format('"a\\n\\\nb"') \
            + extra.split("\n\n", 1)[1] + TEMPLATE + INVOCATIONS
        head = extra.split("\n\n", 1)[0] + "\n\n" + const.format('r#"a\nb"#') \
            + extra.split("\n\n", 1)[1] + TEMPLATE + INVOCATIONS
        self.assertTrue(head.startswith("#![allow(dead_code)]"))
        self.setUp()
        rc, out = self.base_then_head(head, base)
        self.assertEqual(rc, 0, f"q1 control: output={out!r}")

    # ---- thirteenth round (q2): BOM / doc-block / NBSP evade the shebang check ----

    def test_q2_shebang_evasions_block(self) -> None:
        d = chr(36)
        q1_body = ("fn out(v: usize) -> usize { let _s = \"//\"; v * LIMIT }\n"
                   "const LIMIT: usize = @LIM@;\n"
                   "macro_rules! t { (" + d + "name:ident, " + d + "v:expr) => { #[test] "
                   "fn " + d + "name() { assert_eq!(out(" + d + "v), 1); } }; }\n"
                   "t!(one, 1);\n")
        tmpl = TEMPLATE.replace("assert_eq!(" + d + "v, 1);",
                                "assert_eq!(out(" + d + "v), 1);")
        tail = tmpl + INVOCATIONS
        cases = {
            "bom": ("﻿#!x\"\n", q1_body, "﻿"),
            "doc_block": ("#!/**\nfn out(v: usize) -> usize { v * LIMIT }\n#\n// */\n"
                          "[allow(dead_code)]\nfn _pad() {}\nconst LIMIT: usize = @LIM@;\n",
                          tail, "/**"),
            "nbsp": ("#! [allow(dead_code)] /*\nfn out(v: usize) -> usize { v * LIMIT }\n"
                     "// */\nconst LIMIT: usize = @LIM@;\n", tail, " "),
        }
        for kind, (first, rest, marker) in cases.items():
            with self.subTest(kind=kind):
                self.setUp()
                full = first + rest
                self.assertIn(marker, full)
                head = full.replace("@LIM@", "1")
                base = full.replace("@LIM@", "2")
                rc, out = self.base_then_head(head, base)
                self.assertNotEqual(rc, 0, f"q2 {kind}: output={out!r}")


if __name__ == "__main__":
    unittest.main()
