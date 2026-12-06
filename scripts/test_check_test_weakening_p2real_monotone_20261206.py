#!/usr/bin/env python3
"""RED: monotonicity of the plain-body hand-off / const cut against main.

Counterexample (traced by reading, executed here): an integration test file with
a `macro_rules!` template holding `#[test]`, a plain `#[test] fn t`, and a dead
fixture `#[allow(dead_code)] const B: u32 = if true { 1 } else { 2 }\\n;`. The
head edits a NON-assert line of `t` (`let x = 1;` -> `let x = 2;`, asserts
unchanged) and inserts a blank line between `}` and `;` inside B.

Main (f204755b2) is expected to answer rc 1 with an `assertion-changed` finding
naming `t`, and rc 0 only with the ack. The branch must never be more permissive
than main: it must not return rc 0 without the ack.

The main-side gate is OBSERVED, not assumed: the gate scripts are extracted at
MAIN_REF with `git show` into a scratch dir and run on the same input.
"""
from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

_HERE = Path(__file__).resolve().parent
_SRC = _HERE / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes_mono", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)

MAIN_REF = "f204755b2"
REL = "crates/c/tests/mono.rs"
D = chr(36)

PRE = ("macro_rules! tpl {\n    (" + D + "name:ident, " + D + "v:expr) => {\n        #[test]\n"
       "        fn " + D + "name() {\n            assert_eq!(" + D + "v, 1);\n        }\n    };\n}\n\n"
       "tpl!(a, 1);\ntpl!(b, 1);\n\n")
B_BASE = "#[allow(dead_code)]\nconst B: u32 = if true { 1 } else { 2 }\n;\n\n"
B_HEAD = "#[allow(dead_code)]\nconst B: u32 = if true { 1 } else { 2 }\n\n;\n\n"
T_BASE = "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"
T_HEAD = T_BASE.replace("let x = 1;", "let x = 2;")

BASE = PRE + B_BASE + T_BASE
HEAD_BOTH = PRE + B_HEAD + T_HEAD     # counterexample: t edited AND B reformatted
HEAD_PLAIN_ONLY = PRE + B_BASE + T_HEAD  # control: only the plain test edited


def _git(*args: str) -> str:
    return subprocess.run(["git", "-C", str(_HERE.parent), *args], check=True,
                          capture_output=True, text=True).stdout


class PlainBodyMonotone(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git

    def _main_scripts(self) -> Path:
        td = tempfile.TemporaryDirectory(prefix="twmain.")
        self.addCleanup(td.cleanup)
        d = Path(td.name)
        names = [n for n in _git("ls-tree", "--name-only", MAIN_REF, "scripts/").split()
                 if n.endswith(".py")]
        names = [n for n in names
                 if Path(n).name.startswith(("weakening_", "staged_scope", "check-test-weakening"))]
        self.assertIn("scripts/check-test-weakening.py", names)
        for n in names:
            (d / Path(n).name).write_text(_git("show", f"{MAIN_REF}:{n}"))
        return d

    def run_gate(self, script_dir: Path, head: str, msg: str = "edit t\n") -> tuple[int, str]:
        self.setUp()  # fresh temp repo per run
        self.file = self.repo / REL
        self.file.write_text(BASE)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(head)
        self.git("add", "-A")
        self.assertIn("mono.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text(msg)
        r = subprocess.run([sys.executable, str(script_dir / "check-test-weakening.py"),
                            "--repo", str(self.repo), "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=120)
        return r.returncode, r.stdout + r.stderr

    ACK = f"\ntest-weakening-justified: {REL}:assertion-changed - non-assert line of t edited\n"

    def test_main_side_observed_rc1_assertion_changed_naming_t(self) -> None:
        rc, out = self.run_gate(self._main_scripts(), HEAD_BOTH)
        self.assertEqual(rc, 1, f"main: output={out!r}")
        self.assertIn("assertion-changed", out, f"main: output={out!r}")
        self.assertRegex(out, r"\bt\b", f"main: finding must name t; output={out!r}")
        rc2, out2 = self.run_gate(self._main_scripts(), HEAD_BOTH, "edit t\n" + self.ACK)
        self.assertEqual(rc2, 0, f"main acked: output={out2!r}")

    def test_branch_never_clean_without_ack_on_counterexample(self) -> None:
        rc, out = self.run_gate(_HERE, HEAD_BOTH)
        self.assertNotEqual(rc, 0, f"branch must not be clean without the ack: output={out!r}")
        self.assertEqual(rc, 1, f"branch: output={out!r}")
        self.assertIn("assertion-changed", out, f"branch: output={out!r}")
        self.assertRegex(out, r"\bt\b", f"branch: finding must name t; output={out!r}")
        rc2, out2 = self.run_gate(_HERE, HEAD_BOTH, "edit t\n" + self.ACK)
        self.assertEqual(rc2, 0, f"branch acked: output={out2!r}")

    def test_control_cut_does_not_change_main_verdict_when_plain_only_edit(self) -> None:
        rm, om = self.run_gate(self._main_scripts(), HEAD_PLAIN_ONLY)
        rb, ob = self.run_gate(_HERE, HEAD_PLAIN_ONLY)
        self.assertEqual(rb, rm, f"branch rc {rb} != main rc {rm}; branch={ob!r} main={om!r}")
        for kind in ("assertion-changed", "assertion-removed", "test-removed"):
            self.assertEqual(kind in ob, kind in om,
                             f"kind {kind} differs; branch={ob!r} main={om!r}")


if __name__ == "__main__":
    unittest.main()
