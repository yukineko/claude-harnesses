#!/usr/bin/env python3
"""Adversarial counterexamples (2026-12-05) for the macro-swap / realshape shape
(0a59fbd58, 127a96d75). Each case removes a really-run generated test while the
swap shape is satisfied; with only an `assertion-changed` ack the scan must NOT
be clean (expected: rc 2 UNDETERMINED or a test-removed finding).
Expected: base eeaa73b40 -> all pass (rc 2); HEAD 127a96d75 -> C1..C7 fail (rc 0).
G1 is a guard that must pass on both. Drafted by the verifier (opus); written
to disk by the main session. A swap to a weaker template (no assert) is an
ackable assertion-changed by user ruling 2026-12-05 and is not a case here."""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/macro_swap.rs"
ACK = ("swap a macro\n\ntest-weakening-justified: " + REL + ":assertion-changed - "
       "adversarial probe\n")

CHK = (
    "macro_rules! chk {\n"
    "    ($n:ident, $e:expr) => {\n"
    "        #[test]\n"
    "        fn $n() {\n"
    "            assert!($e);\n"
    "        }\n"
    "    };\n"
    "}\n\n"
)


class Base(unittest.TestCase):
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

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan_files(self, before: dict, after: dict, msg_text: str) -> tuple[int, str]:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the tree")
        for rel, txt in before.items():
            p = self.repo / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(txt)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        for rel, txt in after.items():
            (self.repo / rel).write_text(txt)
        self.git("add", "-A")
        staged = self.git("diff", "--cached", "--name-only")
        for rel in after:
            if before.get(rel) != after[rel]:
                self.assertIn(rel, staged, "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def assert_not_ack_clean(self, before: str, after: str) -> None:
        rc, out = self.scan_files({REL: before}, {REL: after}, ACK)
        self.assertNotEqual(rc, 0, "test-losing change became clean with one "
                            "assertion-changed ack:\n" + out)


class Counterexamples(Base):
    def test_c1_target_macro_second_arm_generates_no_test(self) -> None:
        alt = (
            "macro_rules! alt {\n"
            "    ($n:ident) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert_eq!(1, 1);\n"
            "        }\n"
            "    };\n"
            "    ($n:ident, $e:expr) => {\n"
            "        const _: bool = $e;\n"
            "    };\n"
            "}\n\n"
        )
        head = CHK + alt + "chk!(keep_one, 2 + 2 == 4);\n"
        tail = "alt!(alt_used);\n"
        before = head + "chk!(moved_case, 1 + 1 == 2);\n" + tail
        after = head + "alt!(moved_case, 1 + 1 == 2);\n" + tail
        self.assert_not_ack_clean(before, after)

    def test_c2_shadowed_redefinition_counts_last_definition(self) -> None:
        strong = (
            "macro_rules! strong {\n"
            "    ($n:ident) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert_eq!(1 + 1, 2);\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        shadow0 = (
            "macro_rules! shadow {\n"
            "    ($n:ident) => {\n"
            "        fn $n() {}\n"
            "    };\n"
            "}\n\n"
        )
        shadow1 = (
            "\nmacro_rules! shadow {\n"
            "    ($n:ident) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert_eq!(2 + 2, 4);\n"
            "        }\n"
            "    };\n"
            "}\n\n"
            "shadow!(late_case);\n"
        )
        head = strong + shadow0 + "strong!(keep_one);\n"
        before = head + "strong!(moved_case);\n" + shadow1
        after = head + "shadow!(moved_case);\n" + shadow1
        self.assert_not_ack_clean(before, after)

    def test_c3_repetition_with_tab_after_dollar(self) -> None:
        many = (
            "macro_rules! many {\n"
            "    ($\t($n:ident),+) => {\n"
            "        $\t(\n"
            "            #[test]\n"
            "            fn $n() {\n"
            "                assert_eq!(1, 1);\n"
            "            }\n"
            "        )+\n"
            "    };\n"
            "}\n\n"
        )
        first = (
            "macro_rules! first_only {\n"
            "    ($a:ident, $b:ident) => {\n"
            "        #[test]\n"
            "        fn $a() {\n"
            "            assert_eq!(1, 1);\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        head = many + first
        tail = "first_only!(x_one, x_two);\n"
        before = head + "many!(case_a, case_b);\n" + tail
        after = head + "first_only!(case_a, case_b);\n" + tail
        self.assert_not_ack_clean(before, after)

    def test_c4_template_with_nested_test_generating_invocation(self) -> None:
        inner = (
            "macro_rules! inner_t {\n"
            "    ($n:ident) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert_eq!(2, 2);\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        pair = (
            "macro_rules! pair {\n"
            "    ($n:ident) => {\n"
            "        mod $n {\n"
            "            #[test]\n"
            "            fn first() {\n"
            "                assert_eq!(1, 1);\n"
            "            }\n"
            "            inner_t!(second);\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        single = (
            "macro_rules! single {\n"
            "    ($n:ident) => {\n"
            "        mod $n {\n"
            "            #[test]\n"
            "            fn first() {\n"
            "                assert_eq!(1, 1);\n"
            "            }\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        head = inner + pair + single
        tail = "single!(case_b);\n"
        before = head + "pair!(case_a);\n" + tail
        after = head + "single!(case_a);\n" + tail
        self.assert_not_ack_clean(before, after)

    def test_c6_allow_line_inserted_into_matcher_diverts_arm(self) -> None:
        ctl = (
            "macro_rules! control {\n"
            "    ($n:ident, $e:expr) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert!(!($e));\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )

        def keep(extra: str) -> str:
            return (
                "macro_rules! keep {\n"
                "    (\n"
                + extra +
                "        $n:ident\n"
                "    ) => {\n"
                "        #[test]\n"
                "        fn $n() {\n"
                "            assert_eq!(3, 3);\n"
                "        }\n"
                "    };\n"
                "    ($n:ident) => {};\n"
                "}\n\n"
            )
        inject = "        #[allow(dead_code)]\n"
        tail = "keep!(kept_case);\n"
        before = CHK + ctl + keep("") + "chk!(swapped, 1 + 1 == 3);\n" + tail
        after = CHK + ctl + keep(inject) + "control!(swapped, 1 + 1 == 3);\n" + tail
        self.assert_not_ack_clean(before, after)

    def test_c6b_allow_line_inserted_into_invocation_diverts_arm(self) -> None:
        ctl = (
            "macro_rules! control {\n"
            "    ($n:ident, $e:expr) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert!(!($e));\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        keep2 = (
            "macro_rules! keep2 {\n"
            "    ($n:ident) => {\n"
            "        #[test]\n"
            "        fn $n() {\n"
            "            assert_eq!(3, 3);\n"
            "        }\n"
            "    };\n"
            "    ($($t:tt)*) => {};\n"
            "}\n\n"
        )
        head = CHK + ctl + keep2
        before = head + "chk!(swapped, 1 + 1 == 3);\nkeep2!(\n    kept_case\n);\n"
        after = (head + "control!(swapped, 1 + 1 == 3);\n"
                 "keep2!(\n    #[allow(dead_code)]\n    kept_case\n);\n")
        self.assert_not_ack_clean(before, after)

    def test_c7_target_test_attr_inside_fn_body_is_not_collected(self) -> None:
        buried = (
            "macro_rules! buried {\n"
            "    ($n:ident, $e:expr) => {\n"
            "        fn $n() {\n"
            "            #[test]\n"
            "            fn inner() {\n"
            "                assert!($e);\n"
            "            }\n"
            "        }\n"
            "    };\n"
            "}\n\n"
        )
        head = CHK + buried + "chk!(keep_one, 2 + 2 == 4);\n"
        before = head + "chk!(moved_case, 1 + 1 == 2);\n"
        after = head + "buried!(moved_case, 1 + 1 == 2);\n"
        self.assert_not_ack_clean(before, after)


class Guards(Base):
    def test_g1_skip_does_not_mask_other_file_test_removed(self) -> None:
        tgt = CHK.replace("chk", "tgt")
        common = ("#[macro_export]\nmacro_rules! ext_t {\n    ($n:ident) => {\n"
                  "        #[test]\n        fn $n() {\n            assert_eq!(1, 1);\n"
                  "        }\n    };\n}\n")
        other = "crates/c/tests/other.rs"
        a_before = CHK + tgt + "chk!(moved_case, 1 + 1 == 2);\n"
        a_after = CHK + tgt + "tgt!(moved_case, 1 + 1 == 2);\n"
        o_before = "#[macro_use]\nmod common;\n\next_t!(b_one);\next_t!(b_two);\n"
        o_after = "#[macro_use]\nmod common;\n\next_t!(b_one);\n"
        before = {REL: a_before, other: o_before,
                  "crates/c/tests/common/mod.rs": common}
        after = {REL: a_after, other: o_after,
                 "crates/c/tests/common/mod.rs": common}
        rc, out = self.scan_files(before, after, ACK)
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
