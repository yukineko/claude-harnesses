#!/usr/bin/env python3
"""RED tests: user ruling 2026-12-12 (「削除の承認経路を足す」). A Rust test file
whose `macro_rules!` template generates `#[test]` fns is, when DELETED as a
whole, no longer Undetermined (exit 2, not ackable) if the same staged diff
ADDS a replacement test file under the same crate's `tests/` dir that defines a
`#[test] fn` for every name the old file generated. It becomes an ordinary
ackable finding of kind `macro-file-replaced`:

    test-weakening-justified: <deleted path>:macro-file-replaced - <reason>

Not an automatic safe shape (ruling 2026-12-08 stands): without the ack line it
BLOCKS (exit 1). Contract (exit codes 0 clean / 1 violation / 2 undetermined):

  1. delete + full replacement + ack line  -> 0
  2. same without the ack line             -> 1, output carries the ack hint
  3. replacement misses a generated name   -> blocked even WITH the ack line
                                              (stricter: not ackable), names listed
  4. delete without any replacement        -> 2 (Undetermined, as before)
  5. generated names not enumerable        -> 2 (Undetermined)
  6. an EDIT (not delete) of a macro file  -> 2 (Undetermined, as before)
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "check-test-weakening.py"
OLD_REL = "crates/demo/tests/macro_old.rs"
NEW_REL = "crates/demo/tests/replacement.rs"
ACK = (f"test-weakening-justified: {OLD_REL}:macro-file-replaced - "
       f"tests moved to {NEW_REL} as plain fns\n")

OLD = """\
macro_rules! case {
    ($name:ident, $v:expr) => {
        #[test]
        fn $name() {
            assert_eq!(1 + 1, $v);
        }
    };
}

case!(alpha, 2);
case!(beta, 2);

#[test]
fn plain_one() {
    assert!(true);
}
"""

NEW_FULL = """\
// Replacement written without a template.
use std::collections::HashMap;

#[test]
fn alpha() {
    let m: HashMap<u8, u8> = HashMap::new();
    assert_eq!(m.len() + 2, 2);
}

#[test]
fn beta() {
    assert_eq!(2, 2);
}

#[test]
fn plain_one() {
    assert!(true);
}
"""

NEW_MISSING_BETA = NEW_FULL.replace("#[test]\nfn beta() {\n    assert_eq!(2, 2);\n}\n\n", "")

# Names come from a macro-computed identifier: not enumerable.
OLD_UNENUM = """\
macro_rules! case {
    ($v:expr) => {
        #[test]
        fn fixed_name() {
            assert_eq!(1 + 1, $v);
        }
    };
}

case!(2);
case!(3);
"""


class MacroFileReplaced(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory()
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
        (self.repo / "crates/demo/tests").mkdir(parents=True)
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def run_scan(self, base_src: str, stage, msg: str):
        """Commit `base_src` as OLD_REL, then apply `stage(repo)`, stage all, scan."""
        (self.repo / OLD_REL).write_text(base_src)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "base")
        stage(self.repo)
        self.git("add", "-A")
        self.assertTrue(self.git("diff", "--cached", "--name-only").strip(),
                        "anti-vacuity: a change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text(msg)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=120)
        return r.returncode, r.stdout + r.stderr

    @staticmethod
    def delete_and_add(new_src):
        def stage(repo: Path) -> None:
            (repo / OLD_REL).unlink()
            if new_src is not None:
                (repo / NEW_REL).write_text(new_src)
        return stage

    def test_1_delete_full_replacement_with_ack_passes(self) -> None:
        rc, out = self.run_scan(OLD, self.delete_and_add(NEW_FULL), "swap\n\n" + ACK)
        self.assertEqual(rc, 0, f"ack + full replacement must pass\n{out}")
        self.assertIn("macro-file-replaced", out)

    def test_2_no_ack_blocks_with_hint(self) -> None:
        rc, out = self.run_scan(OLD, self.delete_and_add(NEW_FULL), "swap\n")
        self.assertEqual(rc, 1, f"must block (ackable finding), not undetermined\n{out}")
        self.assertIn("macro-file-replaced", out)
        self.assertIn("test-weakening-justified:", out)

    def test_3_missing_name_blocks_even_with_ack(self) -> None:
        rc, out = self.run_scan(OLD, self.delete_and_add(NEW_MISSING_BETA), "swap\n\n" + ACK)
        self.assertNotEqual(rc, 0, f"missing generated name must block\n{out}")
        self.assertIn("beta", out, "the missing name must be listed")

    def test_4_delete_without_replacement_is_undetermined(self) -> None:
        rc, out = self.run_scan(OLD, self.delete_and_add(None), "drop\n\n" + ACK)
        self.assertEqual(rc, 2, f"no replacement: undetermined as before\n{out}")

    def test_5_names_not_enumerable_is_undetermined(self) -> None:
        rc, out = self.run_scan(OLD_UNENUM, self.delete_and_add(NEW_FULL), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, f"cannot enumerate names: undetermined\n{out}")

    def test_6_edit_of_macro_file_is_still_undetermined(self) -> None:
        edited = OLD.replace("assert_eq!(1 + 1, $v);",
                             "let w = 1 + 1;\n            assert_eq!(w, $v);")
        self.assertNotEqual(edited, OLD, "anti-vacuity: the edit applied")

        def stage(repo: Path) -> None:
            (repo / OLD_REL).write_text(edited)
            (repo / NEW_REL).write_text(NEW_FULL)
        rc, out = self.run_scan(OLD, stage, "edit\n\n" + ACK)
        self.assertEqual(rc, 2, f"edit stays undetermined\n{out}")


# --- verifier findings on 0d29e5292 (2026-12-12), RED first ---------------------

# (1) the test attribute arrives as a macro ARGUMENT: `m2!(gamma, test)` is a third
# generated test the invocation counter never sees; "all N names" would be false.
OLD_ATTR_ARG = OLD + """
macro_rules! m2 {
    ($n:ident, $a:meta) => {
        #[$a]
        fn $n() {
            assert_eq!(1, 1);
        }
    };
}

m2!(gamma, test);
"""

# (4) the real target shapes: attribute-repetition prefix then `$name:ident:`.
OLD_REAL_META = """\
macro_rules! hole {
    ($(#[$m:meta])* $name:ident: $setup:expr, $cmd:expr) => {
        $(#[$m])*
        #[test]
        fn $name() {
            holes_after($setup, $cmd);
        }
    };
}

hole!(h_one: "", "echo one");
hole!(h_two: "", "echo two");
hole!(#[ignore = "backlog 1: red"] h_three: "", "echo three");
"""
OLD_REAL_DENY = """\
macro_rules! deny {
    ($name:ident: $cmd:expr) => {
        #[test]
        fn $name() {
            assert_eq!(verdict($cmd), "deny", "{}", $cmd);
        }
    };
}

deny!(d_one: "git rm a");
deny!(d_two: "git rm b");
"""


def plain(*names: str) -> str:
    return "// replacement\n" + "".join(
        f"#[test]\nfn {n}() {{\n    assert_eq!({i} + 1, {i} + 1);\n}}\n\n"
        for i, n in enumerate(names))


class MacroFileReplacedVerifierFindings(MacroFileReplaced):
    def test_7_attr_argument_template_is_not_enumerable(self) -> None:
        rc, out = self.run_scan(OLD_ATTR_ARG, self.delete_and_add(NEW_FULL), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, f"a fn-defining template not enumerated -> undetermined\n{out}")

    def test_8a_replacement_in_nested_dir_is_not_a_replacement(self) -> None:
        def stage(repo: Path) -> None:
            (repo / OLD_REL).unlink()
            (repo / "crates/demo/tests/data").mkdir()
            (repo / "crates/demo/tests/data/r.rs").write_text(NEW_FULL)
        rc, out = self.run_scan(OLD, stage, "swap\n\n" + ACK)
        self.assertEqual(rc, 2, f"only top-level <crate>/tests/*.rs counts\n{out}")

    def test_8b_cfg_out_replacement_is_not_enumerable(self) -> None:
        cfg = NEW_FULL.replace("#[test]\nfn beta", '#[cfg(any())]\n#[test]\nfn beta')
        self.assertNotEqual(cfg, NEW_FULL)
        rc, out = self.run_scan(OLD, self.delete_and_add(cfg), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, f"cfg'd-out names must not count\n{out}")

    def test_8c_ignored_replacement_is_not_enumerable(self) -> None:
        ign = NEW_FULL.replace("#[test]\nfn beta", '#[test]\n#[ignore]\nfn beta')
        self.assertNotEqual(ign, NEW_FULL)
        rc, out = self.run_scan(OLD, self.delete_and_add(ign), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, f"ignored names must not count\n{out}")

    def test_8d_finding_tells_reviewer_to_check_bodies(self) -> None:
        rc, out = self.run_scan(OLD, self.delete_and_add(NEW_FULL), "swap\n")
        self.assertEqual(rc, 1, out)
        self.assertIn("bod", out)
        self.assertNotIn("all ", out.split("macro-file-replaced", 1)[1].split("\n", 1)[0])

    def test_9_one_replacement_name_cannot_cover_two_deleted_files(self) -> None:
        other = "crates/demo/tests/macro_old2.rs"

        def stage(repo: Path) -> None:
            (repo / OLD_REL).unlink()
            (repo / other).unlink()
            (repo / NEW_REL).write_text(NEW_FULL)
        (self.repo / other).write_text(OLD)
        ack2 = ACK + ACK.replace("macro_old.rs", "macro_old2.rs")
        rc, out = self.run_scan(OLD, stage, "swap\n\n" + ack2)
        self.assertEqual(rc, 2, f"shared alpha/beta across two files is not distinct\n{out}")

    def test_10a_real_shape_attr_repetition_prefix(self) -> None:
        rc, out = self.run_scan(OLD_REAL_META,
                                self.delete_and_add(plain("h_one", "h_two", "h_three")),
                                "swap\n\n" + ACK)
        self.assertEqual(rc, 0, f"hole!(#[ignore..] name: ..) shape must enumerate\n{out}")

    def test_10b_real_shape_missing_name_blocks(self) -> None:
        rc, out = self.run_scan(OLD_REAL_META,
                                self.delete_and_add(plain("h_one", "h_two")), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)
        self.assertIn("h_three", out)

    def test_10c_real_shape_name_colon(self) -> None:
        rc, out = self.run_scan(OLD_REAL_DENY,
                                self.delete_and_add(plain("d_one", "d_two")), "swap\n\n" + ACK)
        self.assertEqual(rc, 0, f"deny!(name: ..) shape must enumerate\n{out}")

    def test_10d_cfg_attr_on_invocation_is_not_enumerable(self) -> None:
        src = OLD_REAL_META.replace('#[ignore = "backlog 1: red"]', "#[cfg(any())]")
        rc, out = self.run_scan(src, self.delete_and_add(plain("h_one", "h_two", "h_three")),
                                "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)


# --- re-verification low findings (2026-12-12), RED first ------------------------

OLD_DUP_INVOC = OLD + "\nmod a {\n    case!(alpha, 2);\n}\nmod b {\n    case!(alpha, 2);\n}\n"
OLD_DUP_PLAIN = OLD + ("\nmod a {\n    #[test]\n    fn gamma() {\n        assert!(true);\n    }\n}\n"
                       "mod b {\n    #[test]\n    fn gamma() {\n        assert!(true);\n    }\n}\n")


class MacroFileReplacedLowFindings(MacroFileReplaced):
    def _with_alpha(self, alpha: str) -> str:
        return plain("beta", "plain_one") + alpha

    def test_11a_duplicate_invocation_name_is_not_enumerable(self) -> None:
        rc, out = self.run_scan(OLD_DUP_INVOC, self.delete_and_add(NEW_FULL), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, f"alpha generated twice, replacement defines it once\n{out}")

    def test_11b_duplicate_plain_name_is_not_enumerable(self) -> None:
        rc, out = self.run_scan(OLD_DUP_PLAIN, self.delete_and_add(NEW_FULL + plain("gamma")),
                                "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)

    def test_12_replacement_test_inside_fn_body_does_not_count(self) -> None:
        src = self._with_alpha("fn wrap() {\n    #[test]\n    fn alpha() {\n        assert!(true);\n    }\n}\n")
        rc, out = self.run_scan(OLD, self.delete_and_add(src), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)

    def test_13_replacement_test_inside_const_block_does_not_count(self) -> None:
        src = self._with_alpha("const _: () = {\n    #[test]\n    fn alpha() {\n        assert!(true);\n    }\n};\n")
        rc, out = self.run_scan(OLD, self.delete_and_add(src), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)

    def test_14_replacement_test_nested_in_test_body_does_not_count(self) -> None:
        src = self._with_alpha("#[test]\nfn outer() {\n    #[test]\n    fn alpha() {\n        assert!(true);\n    }\n}\n")
        rc, out = self.run_scan(OLD, self.delete_and_add(src), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)

    def test_15_replacement_test_inside_mod_counts(self) -> None:
        src = self._with_alpha("mod inner {\n    #[test]\n    fn alpha() {\n        assert!(true);\n    }\n}\n")
        rc, out = self.run_scan(OLD, self.delete_and_add(src), "swap\n\n" + ACK)
        self.assertEqual(rc, 0, out)


# --- rename-paired replacement (real use, 2026-12-12), RED first -----------------

PAD = "".join(f"// shared context line {i} kept verbatim in both files\n" for i in range(40))
OLD_BIG = PAD + OLD
NEW_SIMILAR = PAD + "\n" + plain("alpha", "beta", "plain_one")


class MacroFileRenamePaired(MacroFileReplaced):
    def _scan_similar(self, new_src: str, msg: str, new_rel: str = NEW_REL):
        def stage(repo: Path) -> None:
            (repo / OLD_REL).unlink()
            (repo / new_rel).write_text(new_src)
        rc, out = self.run_scan(OLD_BIG, stage, msg)
        status = self.git("diff", "--cached", "-M", "--name-status")
        self.assertTrue(status.startswith("R"), f"anti-vacuity: git pairs a rename\n{status}")
        return rc, out

    def test_16a_rename_paired_replacement_with_ack_passes(self) -> None:
        rc, out = self._scan_similar(NEW_SIMILAR, "swap\n\n" + ACK)
        self.assertEqual(rc, 0, out)
        self.assertIn("macro-file-replaced", out)

    def test_16b_rename_paired_without_ack_blocks_with_hint(self) -> None:
        rc, out = self._scan_similar(NEW_SIMILAR, "swap\n")
        self.assertEqual(rc, 1, out)
        self.assertIn("test-weakening-justified:", out)

    def test_16c_rename_destination_missing_a_name_is_undetermined(self) -> None:
        rc, out = self._scan_similar(PAD + "\n" + plain("alpha", "plain_one"), "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)
        self.assertIn("beta", out)

    def test_16d_rename_destination_outside_top_level_tests_is_undetermined(self) -> None:
        (self.repo / "crates/demo/tests/data").mkdir()
        rc, out = self._scan_similar(NEW_SIMILAR, "swap\n\n" + ACK, "crates/demo/tests/data/r.rs")
        self.assertEqual(rc, 2, out)

    def test_16e_rename_destination_with_ignore_is_undetermined(self) -> None:
        src = NEW_SIMILAR.replace("#[test]\nfn beta", "#[test]\n#[ignore]\nfn beta")
        self.assertNotEqual(src, NEW_SIMILAR)
        rc, out = self._scan_similar(src, "swap\n\n" + ACK)
        self.assertEqual(rc, 2, out)


# --- verifier false positive on bc4d27af1: unchanged renames must stay clean -----

HELPER_MACRO_FILE = """\
macro_rules! sq {
    ($x:expr) => {
        $x * $x
    };
}

#[test]
fn squares_two() {
    assert_eq!(sq!(2), 4);
}

#[test]
fn squares_three() {
    assert_eq!(sq!(3), 9);
}

#[test]
fn squares_four() {
    assert_eq!(sq!(4), 16);
}
"""
CFG_TEST_FILE = """\
macro_rules! twice {
    ($x:expr) => {
        $x * 2
    };
}

pub fn double(x: u32) -> u32 {
    x * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles() {
        assert_eq!(double(2), 4);
    }

    #[test]
    fn doubles_zero() {
        assert_eq!(double(0), 0);
    }
}
"""


class UnchangedRenamesStayClean(MacroFileReplaced):
    def _rename(self, src: str, old_rel: str, new_rel: str):
        (self.repo / "crates/demo/src").mkdir(parents=True, exist_ok=True)
        (self.repo / old_rel).parent.mkdir(parents=True, exist_ok=True)

        def stage(repo: Path) -> None:
            (repo / old_rel).rename(repo / new_rel)
        (self.repo / old_rel).write_text(src)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "base")
        stage(self.repo)
        self.git("add", "-A")
        status = self.git("diff", "--cached", "-M", "--name-status")
        self.assertTrue(status.startswith("R100"), f"anti-vacuity: pure rename\n{status}")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text("rename\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(m)], cwd=self.repo, env=self.env,
                           capture_output=True, text=True, timeout=120)
        return r.returncode, r.stdout + r.stderr

    def test_17a_helper_macro_plus_plain_tests_rename_is_clean(self) -> None:
        rc, out = self._rename(HELPER_MACRO_FILE, "crates/demo/tests/a_helper.rs",
                               "crates/demo/tests/b_helper.rs")
        self.assertEqual(rc, 0, out)

    def test_17b_src_rename_with_cfg_test_mod_is_clean(self) -> None:
        rc, out = self._rename(CFG_TEST_FILE, "crates/demo/src/a.rs", "crates/demo/src/b.rs")
        self.assertEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
