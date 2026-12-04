#!/usr/bin/env python3
"""RED tests: outside_macro_edit_is_safe fail-opens introduced by 12d7ec455.

Every test asserts the DESIRED outcome (a weakening => gate rc != 0). Each
FAILS on 12d7ec455 and PASSES on the pre-fix gate e538a03e6.

Shape 1 (BodyFile): an out-of-line `mod tests;` body file holds a macro_rules!
template; the gate passes the UNCHANGED declarer text to
outside_macro_edit_is_safe, which is vacuously True there.
Shape 2 (Rename): a macro file renamed into an uncompiled subdir.
"""

from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "check-test-weakening.py"

TEMPLATE = """\
macro_rules! case {
    ($name:ident, $v:expr) => {
        #[test]
        fn $name() {
            assert_eq!($v, 1);
            assert_ne!($v, 2);
        }
    };
}

"""
INVOCATIONS = "case!(a, 1);\ncase!(b, 1);\ncase!(c, 1);\n"
TEMPLATE_DEAD_ARM = TEMPLATE.replace(
    "macro_rules! case {\n", "macro_rules! case {\n    ($name:ident, 1) => {};\n")
TEMPLATE_CFG_OFF = TEMPLATE.replace(
    "        #[test]\n", "        #[cfg(any())]\n        #[test]\n")
TEMPLATE_CONST_ASSERT = (TEMPLATE.replace("assert_eq!($v, 1)", "assert_eq!(1, 1)")
                         .replace("assert_ne!($v, 2)", "assert_ne!(1, 2)"))
TEMPLATE_IF_FALSE = TEMPLATE.replace(
    "            assert_eq!($v, 1);\n            assert_ne!($v, 2);\n",
    "            if false {\n            assert_eq!($v, 1);\n            assert_ne!($v, 2);\n            }\n")
LIB_DECLARER = "pub fn one() -> i32 {\n    1\n}\n\n#[cfg(test)]\nmod tests;\n"


def load_gate(name: str):
    sys.path.insert(0, str(SCRIPT.parent))
    spec = importlib.util.spec_from_file_location(name, str(SCRIPT))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class Harness(unittest.TestCase):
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
        (self.repo / "crates" / "c" / "tests").mkdir(parents=True)
        (self.repo / "crates" / "c" / "src").mkdir(parents=True)
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def write(self, files: dict) -> None:
        for rel, text in files.items():
            p = self.repo / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text)

    def scan(self, before: dict, after: dict, renames: tuple = ()):
        self.write(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        for src, dst in renames:
            (self.repo / dst).parent.mkdir(parents=True, exist_ok=True)
            self.git("mv", src, dst)
        self.write(after)
        self.git("add", "-A")
        staged = self.git("diff", "--cached", "--name-status", "-M")
        self.assertTrue(staged.strip(), "anti-vacuity: something is staged")
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("probe\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)], cwd=self.repo, env=self.env,
                           capture_output=True, text=True, timeout=60)
        return r.returncode, "STAGED:\n" + staged + "GATE rc=" + str(r.returncode) + "\n" + r.stdout + r.stderr

    def assert_not_clean(self, rc: int, out: str) -> None:
        self.assertNotEqual(rc, 0, "gate returned CLEAN for a weakening:\n" + out)


class BodyFile(Harness):
    BODY = "crates/c/src/tests.rs"
    LIB = "crates/c/src/lib.rs"

    def body_case(self, new_template: str):
        self.assertNotEqual(new_template, TEMPLATE, "anti-vacuity: template changed")
        return self.scan({self.LIB: LIB_DECLARER, self.BODY: TEMPLATE + INVOCATIONS},
                         {self.BODY: new_template + INVOCATIONS})

    def test_bodyfile_dead_first_arm(self) -> None:
        self.assert_not_clean(*self.body_case(TEMPLATE_DEAD_ARM))

    def test_bodyfile_cfg_any_on_template_test(self) -> None:
        self.assert_not_clean(*self.body_case(TEMPLATE_CFG_OFF))

    def test_bodyfile_template_asserts_made_constant(self) -> None:
        self.assert_not_clean(*self.body_case(TEMPLATE_CONST_ASSERT))

    def test_bodyfile_template_asserts_under_if_false(self) -> None:
        self.assert_not_clean(*self.body_case(TEMPLATE_IF_FALSE))

    def test_probe_new_helper_on_unchanged_declarer_is_vacuously_true(self) -> None:
        mod = load_gate("ctw_probe")
        if not hasattr(mod.weakening_callassert, "outside_macro_edit_is_safe"):
            self.skipTest("gate revision has no outside_macro_edit_is_safe")
        m = mod._mask_noncode(LIB_DECLARER, self.LIB)
        got = mod.weakening_callassert.outside_macro_edit_is_safe(
            LIB_DECLARER, LIB_DECLARER, m, m,
            (mod.TEST_ATTR_RE, mod.IGNORE_ATTR_RE, mod.SHOULD_PANIC_RE), True)
        self.assertFalse(got, "helper answers True for a text holding no template")


class Rename(Harness):
    SRC = "crates/c/tests/macro_outside.rs"
    DST = "crates/c/tests/off/macro_outside.rs"

    def test_rename_macro_file_into_uncompiled_subdir(self) -> None:
        self.assert_not_clean(*self.scan({self.SRC: TEMPLATE + INVOCATIONS}, {},
                                         renames=((self.SRC, self.DST),)))

    def test_rename_macro_file_into_uncompiled_subdir_with_ws_edit(self) -> None:
        text = TEMPLATE + INVOCATIONS + "\nfn helper() {\n    let _x = 0;\n}\n"
        after = TEMPLATE + INVOCATIONS + "\nfn helper() {\n    let _x =   0;\n}\n"
        self.assert_not_clean(*self.scan({self.SRC: text}, {self.DST: after},
                                         renames=((self.SRC, self.DST),)))


if __name__ == "__main__":
    unittest.main()
