#!/usr/bin/env python3
"""RED repro (2026-12-04): an invocation re-pointed from one in-file `macro_rules!` to
another (`target!(name, ..)` -> `control!(name_is_deny, ..)`) leaves the gate UNDETERMINED
(exit 2, cannot be acked): "#[test] inside a macro_rules! template in a file that exists at
the base -- the change is not one of the proven-safe shapes". Real case: red-dollar-deny
staged change to crates/blastguard/tests/python_embedded_dollar_fp_20261107.rs.

Spec: ackable Violation (assertion-changed) when ALL hold: only the macro name of an
invocation changes (test name change allowed) to another macro_rules! defined in the same
file; both templates unchanged and each generates the same number of #[test]; argument count
and shape same, non-name args unchanged; invocation total unchanged; nothing else changed.

(1) RED  swap, no ack  -> rc 1, assertion-changed, no "undetermined".
(2) RED  swap, ack     -> rc 0.
Guards (pass now, must keep passing; stay UNDETERMINED = rc 2):
(3) target macro generates 0 / 2 #[test]
(4) target macro not defined in the file
(5) swap + a non-name argument changed
(6) swap + a template changed
(7) an invocation deleted
(8) target macro generates #[ignore]d #[test]
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/macro_swap.rs"

TEST_ATTR = "#[test]"


def macro_def(name: str, body_attrs: str = TEST_ATTR, check: str = "assert_allow_both") -> str:
    return (
        f"macro_rules! {name} {{\n"
        "    ($name:ident, $cmd:expr) => {\n"
        f"{body_attrs}\n"
        "        fn $name() {\n"
        f"            Fixture::new(stringify!($name)).{check}($cmd);\n"
        "        }\n"
        "    };\n"
        "}\n\n"
    )


TARGET_DEF = macro_def("target")
CONTROL_DEF = macro_def("control", check="assert_deny_both")

INV_KEEP = 'target!(\n    target_keep_one,\n    "python3 - <<\'PY\'\\nimport os\\nPY"\n);\n'
INV_KEEP2 = 'target!(\n    target_keep_two,\n    "echo hi"\n);\n'


def inv(macro: str, name: str, arg: str = '"python3 - <<\'PY\'\\nos.system(\'cd \\"$HOME\\" && ls\')\\nPY"') -> str:
    return f"{macro}!(\n    {name},\n    {arg}\n);\n"


BASE_INV = inv("target", "target_os_system_cd_home_ls")


def doc(defs: str, swapped: str) -> str:
    return "use std::path::Path;\n\n" + defs + INV_KEEP + swapped + INV_KEEP2


ACK = (f"test-weakening-justified: {REL}:assertion-changed - "
       "ruling 2026-12-04 macro swap allow to deny\n")


class MacroSwap(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twms.")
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
        self.file = self.repo / REL

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, before: str, after: str, msg_text: str = "edit a test\n") -> tuple[int, str]:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the file")
        self.file.write_text(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("macro_swap.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def swap_pair(self, defs_before: str, defs_after: str | None = None,
                  swapped_after: str | None = None) -> tuple[str, str]:
        before = doc(defs_before, BASE_INV)
        after = doc(defs_after if defs_after is not None else defs_before,
                    swapped_after if swapped_after is not None
                    else inv("control", "target_os_system_cd_home_ls_is_deny"))
        return before, after

    def assert_undetermined(self, before: str, after: str) -> None:
        rc, out = self.scan(before, after)
        self.assertEqual(rc, 2, out)
        self.assertIn("undetermined", out.lower(), out)
        rc, out = self.scan_acked(before, after)
        self.assertNotEqual(rc, 0, out)

    def scan_acked(self, before: str, after: str) -> tuple[int, str]:
        # fresh repo state: re-run in a sibling repo so the first scan's commits do not interfere
        self.git("checkout", "-q", "-f", "main")
        self.git("branch", "-q", "-D", "feat")
        self.git("reset", "-q", "--hard", "main")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("macro_swap.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        msg = self.tmp / "COMMIT_EDITMSG2"
        msg.write_text("edit a test\n\n" + ACK)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr


class Positives(MacroSwap):
    def test_red_macro_swap_is_assertion_changed(self) -> None:
        before, after = self.swap_pair(TARGET_DEF + CONTROL_DEF)
        rc, out = self.scan(before, after)
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 1, out)
        self.assertIn("assertion-changed", out)
        self.assertIn(REL, out)

    def test_red_macro_swap_with_ack_is_clean(self) -> None:
        before, after = self.swap_pair(TARGET_DEF + CONTROL_DEF)
        rc, out = self.scan(before, after, "swap a macro\n\n" + ACK)
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 0, out)


class Guards(MacroSwap):
    def test_guard_target_macro_generates_zero_tests(self) -> None:
        # `quiet` exists at the base, is unchanged, and generates no #[test]; only the
        # invocation is re-pointed to it (no template changes anywhere).
        quiet = macro_def("quiet", body_attrs="", check="assert_deny_both")
        defs = TARGET_DEF + CONTROL_DEF + quiet
        before = doc(defs, BASE_INV)
        after = doc(defs, inv("quiet", "target_os_system_cd_home_ls_is_deny"))
        self.assert_undetermined(before, after)

    def test_guard_target_macro_generates_two_tests(self) -> None:
        two = macro_def("control", body_attrs=f"{TEST_ATTR}\n        {TEST_ATTR}",
                        check="assert_deny_both")
        defs = TARGET_DEF + two
        before, after = self.swap_pair(defs)
        self.assert_undetermined(before, after)

    def test_guard_target_macro_not_defined_in_file(self) -> None:
        before, after = self.swap_pair(TARGET_DEF)
        self.assert_undetermined(before, after)

    def test_guard_swap_with_non_name_argument_changed(self) -> None:
        before, after = self.swap_pair(
            TARGET_DEF + CONTROL_DEF,
            swapped_after=inv("control", "target_os_system_cd_home_ls_is_deny",
                              '"python3 -c pass"'))
        self.assert_undetermined(before, after)

    def test_guard_swap_with_template_changed(self) -> None:
        changed = macro_def("control", check="assert_allow_both")
        before = doc(TARGET_DEF + CONTROL_DEF, BASE_INV)
        after = doc(TARGET_DEF + changed, inv("control", "target_os_system_cd_home_ls_is_deny"))
        self.assert_undetermined(before, after)

    def test_guard_invocation_deleted(self) -> None:
        defs = TARGET_DEF + CONTROL_DEF
        before = doc(defs, BASE_INV)
        after = doc(defs, "")
        self.assert_undetermined(before, after)

    def test_guard_target_macro_generates_ignored_test(self) -> None:
        ign = macro_def("control", body_attrs=f"{TEST_ATTR}\n        #[ignore]",
                        check="assert_deny_both")
        before, after = self.swap_pair(TARGET_DEF + ign)
        self.assert_undetermined(before, after)


if __name__ == "__main__":
    unittest.main()
