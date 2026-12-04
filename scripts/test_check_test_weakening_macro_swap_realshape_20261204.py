#!/usr/bin/env python3
"""RED repro (2026-12-04): the real red-dollar-deny change to
crates/blastguard/tests/python_embedded_dollar_fp_20261107.rs is more than a bare macro swap.
Besides `target!(..)` -> `control!(.._is_deny, ..)` it contains
 (a) `#[allow(dead_code)]` added to a now-unused impl method,
 (b) `#[allow(unused_macros)]` added on the line right before `macro_rules! target`,
 (c) an assert_eq! message argument rewritten inside another helper fn (reanchor_args shape),
 (d) the leading `//!` comment line rewritten (plus a `//` block above the macros).
Together they keep the gate UNDETERMINED (exit 2, not ackable).

Positives (RED now):
(1) all of (a)-(d) + swap, no ack -> rc 1, assertion-changed, no "undetermined".
(2) same with the one-line ack     -> rc 0.
Guards (pass now, must stay UNDETERMINED = rc 2, and never rc 0 even when acked):
(3) the added attribute is cfg(..) / cfg_attr(..) / ignore / should_panic / test
    (on the fn position and on the macro position).
(4) #[allow(..)] added AND an invocation removed.
(5) an existing, different attribute is removed (not the allow).
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REL = "crates/c/tests/realshape.rs"

ACK = (f"test-weakening-justified: {REL}:assertion-changed - "
       "ruling 2026-12-04 re-anchor allow to deny\n")


def macro_def(name: str, check: str, attr: str = "") -> str:
    pre = f"{attr}\n" if attr else ""
    return (
        f"{pre}macro_rules! {name} {{\n"
        "    ($name:ident, $cmd:expr) => {\n"
        "        #[test]\n"
        "        fn $name() {\n"
        f"            Fixture::new(stringify!($name)).{check}($cmd);\n"
        "        }\n"
        "    };\n"
        "}\n\n"
    )


def inv(macro: str, name: str, arg: str) -> str:
    return f"{macro}!(\n    {name},\n    {arg}\n);\n"


ARG1 = '"python3 - <<\'PY\'\\nos.system(\'cd \\"$HOME\\" && ls\')\\nPY"'
ARG2 = '"python3 - <<\'PY\'\\nos.system(\'echo \\"$HOME\\"\')\\nPY"'
ARG3 = '"echo hi"'

BASE_HEAD = "//! Targets must be Allow (RED on the branch).\n"
AFTER_HEAD = "//! Targets were Allow; re-anchored to Deny by the 2026-12-04 ruling.\n"

BASE_MSG = "must stay Deny, got {d:?}"
AFTER_MSG = "must be Deny (ruling 2026-12-04), got {d:?}"


def impl_block(head_attr: str, msg: str, inline_attr: bool = True,
               derive: bool = True) -> str:
    return (
        ("#[derive(Debug)]\n" if derive else "")
        + "struct Fixture {\n    n: u32,\n}\n\n"
        "impl Fixture {\n"
        "    fn new(_s: &str) -> Self {\n        Fixture { n: 0 }\n    }\n\n"
        + ("    #[inline]\n" if inline_attr else "")
        + "    fn helper(&self) -> u32 {\n        self.n\n    }\n\n"
        + (f"    {head_attr}\n" if head_attr else "")
        + "    fn assert_allow_both(&self, command: &str) {\n"
        "        assert_eq!(self.n, 0, \"`{command}` must be Allow\");\n"
        "    }\n\n"
        "    fn assert_deny_both(&self, command: &str) {\n"
        f"        assert_eq!(self.n, 0, \"`{{command}}` {msg}\");\n"
        "    }\n"
        "}\n\n"
    )


def build(*, after: bool, fn_attr: str = "", macro_attr: str = "",
          drop_inline: bool = False, drop_derive: bool = False,
          drop_invocation: bool = False) -> str:
    if not after:
        s = BASE_HEAD + "\n" + impl_block("", BASE_MSG)
        s += macro_def("target", "assert_allow_both")
        s += macro_def("control", "assert_deny_both")
        s += "// ---- targets: literal $VAR is Allow ----\n\n"
        s += inv("target", "target_a", ARG1)
        s += inv("target", "target_b", ARG2)
        s += inv("target", "target_c", ARG3)
        return s
    s = AFTER_HEAD + "\n"
    s += impl_block(fn_attr, AFTER_MSG, inline_attr=not drop_inline,
                    derive=not drop_derive)
    s += ("// The former Allow targets are invoked through `control!` below (Deny):\n"
          "// re-anchored by user ruling 2026-12-04.\n")
    s += macro_def("target", "assert_allow_both", macro_attr)
    s += macro_def("control", "assert_deny_both")
    s += "// ---- targets: literal $VAR is Deny (ruling 2026-12-04) ----\n\n"
    s += inv("control", "target_a_is_deny", ARG1)
    s += inv("control", "target_b_is_deny", ARG2)
    if not drop_invocation:
        s += inv("control", "target_c_is_deny", ARG3)
    return s


class RealShape(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twrs.")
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

    def run_gate(self, msg_text: str) -> tuple[int, str]:
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text(msg_text)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def stage_after(self, before: str, after: str) -> None:
        self.assertNotEqual(before, after, "anti-vacuity: the edit changes the file")
        self.file.write_text(before)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn("realshape.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")

    def scan(self, before: str, after: str, msg_text: str = "edit a test\n") -> tuple[int, str]:
        self.stage_after(before, after)
        return self.run_gate(msg_text)

    def assert_undetermined_even_acked(self, before: str, after: str) -> None:
        self.stage_after(before, after)
        rc, out = self.run_gate("edit a test\n")
        self.assertEqual(rc, 2, out)
        self.assertIn("undetermined", out.lower(), out)
        rc, out = self.run_gate("edit a test\n\n" + ACK)
        self.assertNotEqual(rc, 0, out)


def full_after(**kw: object) -> str:
    kw.setdefault("fn_attr", "#[allow(dead_code)]")
    kw.setdefault("macro_attr", "#[allow(unused_macros)]")
    return build(after=True, **kw)  # type: ignore[arg-type]


class Positives(RealShape):
    def test_red_real_shape_is_assertion_changed(self) -> None:
        rc, out = self.scan(build(after=False), full_after())
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 1, out)
        self.assertIn("assertion-changed", out)
        self.assertIn(REL, out)

    def test_red_real_shape_with_ack_is_clean(self) -> None:
        rc, out = self.scan(build(after=False), full_after(), "re-anchor\n\n" + ACK)
        self.assertNotIn("undetermined", out.lower(), out)
        self.assertEqual(rc, 0, out)


class Guards(RealShape):
    def test_guard_invocation_removed_with_allow(self) -> None:
        self.assert_undetermined_even_acked(
            build(after=False), full_after(drop_invocation=True))

    def test_guard_other_inline_attribute_removed(self) -> None:
        self.assert_undetermined_even_acked(
            build(after=False), full_after(drop_inline=True))

    def test_guard_other_derive_attribute_removed(self) -> None:
        self.assert_undetermined_even_acked(
            build(after=False), full_after(drop_derive=True))


BAD_ATTRS = {
    "cfg": '#[cfg(feature = "x")]',
    "cfg_attr": '#[cfg_attr(unix, ignore)]',
    "ignore": "#[ignore]",
    "should_panic": "#[should_panic]",
    "test": "#[test]",
}


def _make(position: str, attr: str):
    def t(self: RealShape) -> None:
        if position == "fn":
            after = full_after(fn_attr=attr)
        else:
            after = full_after(macro_attr=attr)
        self.assert_undetermined_even_acked(build(after=False), after)
    return t


for _n, _a in BAD_ATTRS.items():
    for _pos in ("fn", "macro"):
        setattr(Guards, f"test_guard_added_{_n}_on_{_pos}", _make(_pos, _a))


if __name__ == "__main__":
    unittest.main()
