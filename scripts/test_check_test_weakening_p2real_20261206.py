#!/usr/bin/env python3
"""RED repro on the REAL file: the edit of the plain test
`requirements_pins_are_sent_and_everything_else_is_undetermined` in
crates/hostaudit/tests/deps_p2_lockfiles.rs (a file that also holds a
`macro_rules! unparsable` template with `#[test]`) is still refused as

    check-test-weakening: undetermined -- ... #[test] inside a macro_rules! template ...

even with the plain-body hand-off. The fixtures are byte copies of the base and
head of that file. Expected: an ackable finding (rc 1, assertion-changed and/or
assertion-removed), never "undetermined" (rc 2); and a justified line per printed
kind clears it (rc 0).
"""
from __future__ import annotations

import importlib.util
import subprocess
import sys
import unittest
from pathlib import Path

_HERE = Path(__file__).resolve().parent
_SRC = _HERE / "test_check_test_weakening_macro_expand_safe_shapes_20261206.py"
_spec = importlib.util.spec_from_file_location("_expand_safe_shapes_p2real", _SRC)
_m = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_m)

FIX = _HERE / "fixtures" / "ctw_p2real_20261206"
REL = "crates/hostaudit/tests/deps_p2_lockfiles.rs"
KINDS = ("assertion-changed", "assertion-removed")


class P2Real(unittest.TestCase):
    setUp = _m.MacroExpandSafeShapes.setUp
    git = _m.MacroExpandSafeShapes.git

    def run_gate(self, msg: str = "re-anchor p2 requirements ruling\n",
                 start: str = "base.rs.txt", mid: "str | None" = None) -> tuple[int, str]:
        """`start` is committed on local `main` (the gate's default base is the
        merge-base of local main and HEAD, weakening_vcs.resolve_base +
        check-test-weakening.scan); with `mid`, that fixture is committed on the
        branch before head is staged, so the scanned range is start -> head."""
        self.setUp()
        base = (FIX / start).read_text()
        head = (FIX / "head.rs.txt").read_text()
        self.assertNotEqual(base, head, "anti-vacuity: fixtures differ")
        target = self.repo / REL
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        if mid is not None:
            target.write_text((FIX / mid).read_text())
            self.git("add", "-A")
            self.git("commit", "-q", "-m", "C1 p2 const rewrite")
        target.write_text(head)
        self.git("add", "-A")
        self.assertIn("deps_p2_lockfiles.rs", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text(msg)
        r = subprocess.run([sys.executable, str(_HERE / "check-test-weakening.py"),
                            "--repo", str(self.repo), "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=120)
        return r.returncode, r.stdout + r.stderr

    def test_real_p2_requirements_pins_edit_is_ackable_not_undetermined(self) -> None:
        rc, out = self.run_gate()
        self.assertNotEqual(rc, 2, f"p2real: output={out!r}")
        # the fixture's own test name contains the word, so match the verdict text
        self.assertNotIn("check-test-weakening: undetermined", out, f"p2real: output={out!r}")
        self.assertNotIn("inside a macro_rules! template in a file that exists",
                         out, f"p2real: output={out!r}")
        self.assertEqual(rc, 1, f"p2real: want an ackable finding (1); output={out!r}")
        kinds = [k for k in KINDS if k in out]
        self.assertTrue(kinds, f"p2real: no known kind printed; output={out!r}")
        msg = "re-anchor p2 requirements ruling\n\n" + "".join(
            f"test-weakening-justified: {REL}:{k} - user ruling 2026-12-06: requirements pins are never sent\n"
            for k in kinds)
        rc2, out2 = self.run_gate(msg)
        self.assertEqual(rc2, 0, f"p2real acked: output={out2!r}")

    def test_real_p2_edit_over_merge_base_with_const_rewrite_is_ackable(self) -> None:
        """main still has the escaped-string consts (mainbase); the branch already
        committed the const rewrite (base.rs.txt); head then edits the plain test.
        The scanned range is merge-base(main, HEAD) -> index."""
        kw = {"start": "mainbase.rs.txt", "mid": "base.rs.txt"}
        rc, out = self.run_gate(**kw)
        self.assertNotEqual(rc, 2, f"p2range: output={out!r}")
        self.assertNotIn("check-test-weakening: undetermined", out, f"p2range: output={out!r}")
        self.assertNotIn("inside a macro_rules! template in a file that exists",
                         out, f"p2range: output={out!r}")
        self.assertEqual(rc, 1, f"p2range: want an ackable finding (1); output={out!r}")
        kinds = [k for k in KINDS if k in out]
        self.assertTrue(kinds, f"p2range: no known kind printed; output={out!r}")
        msg = "re-anchor p2 requirements ruling\n\n" + "".join(
            f"test-weakening-justified: {REL}:{k} - user ruling 2026-12-06: requirements pins are never sent\n"
            for k in kinds)
        rc2, out2 = self.run_gate(msg, **kw)
        self.assertEqual(rc2, 0, f"p2range acked: output={out2!r}")


if __name__ == "__main__":
    unittest.main()
