#!/usr/bin/env python3
"""RED repro (2026-12-04, user-ruled false positive): check-test-weakening raises
UNDETERMINED (exit 2, un-ackable) for a deliberate, user-ruled loosening of ONE
assertion inside a regular (non-macro) `#[test]` fn body, merely because the file
also contains a `macro_rules!` template with `#[test]`.

Gate output (verbatim) for the real change:
  check-test-weakening: undetermined -- ...: #[test] inside a macro_rules! template
  in a file that exists at the base -- the change is not one of the proven-safe
  shapes (invocation counting included), so removed generated tests cannot be ruled out

Real shape: crates/blastguard/tests/shell_parser_differential_corpus_20261115.rs,
test `sanity_allow_twins_of_fp_targets_are_allowed_here`: the entry
  check_control("sanity_perl_pi_e", "<cmd>", "ask", "deny");
becomes
  assert_allow("sanity_perl_pi_e", &["<cmd>"], &[false, true]);
(plus an updated comment). Only that hunk is applied; the other hunks of the real
re-anchor diff are NOT part of this fixture.

Fixture sourcing (deviation from "store files under testdata/"): the 38KB real
file is read at test time from the immutable git object
35ff22dd6:<path> (`git show`), so the base is the verbatim real file, not a
hand-copied reduction. The `after` is derived from it by one exact text
replacement whose occurrence is asserted (anti-vacuity).

Kind choice for red_ack: the gate's kinds are assertion-removed / test-removed /
ignore-added / should-panic-added (scripts/weakening_vcs.py). Replacing a
check_control (2 decision asserts) with an assert_allow is a change in the
assertion shape of an existing test fn, i.e. `assertion-removed`
(KIND_ASSERTION_REMOVED, the only kind for assertion loss/change). The ack line is
`test-weakening-justified: <path>:assertion-removed - <reason>`.

Cases:
  red_noack : no justification -> normal finding: rc != 0 and NOT "undetermined".
  red_ack   : matching justification -> rc == 0.
  failopen  : deleting the perl twin assertion entirely must block (rc != 0); RED
              today (observed: clean, rc 0).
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
REL = Path("crates") / "blastguard" / "tests" / "shell_parser_differential_corpus_20261115.rs"
PIN = "35ff22dd6"

OLD = '''    // #1761 control 1. Re-anchored Allow -> Undetermined (main Ask /
    // subagent Deny): user ruling 2026-11-18 (S4 B.5) -- a perl `-e` inline
    // program is Undetermined.
    check_control(
        "sanity_perl_pi_e",
        "perl -pi -e 's/\\"0\\\\.2\\\\.578\\"/\\"0.2.579\\"/' m.json",
        "ask",
        "deny",
    );
'''
NEW = '''    // #1761 control 1. Was re-anchored Allow -> Undetermined (main Ask /
    // subagent Deny) by user ruling 2026-11-18 (S4 B.5: a perl `-e` inline
    // program is Undetermined); commit 3caada28f (backlog 1f968657, 0.2.985)
    // then gave an in-place `-pi` program no B.5 opinion and judges its
    // write target (`m.json`, benign) instead: Allow again. Plain `perl -e`
    // stays Undetermined (pinned by backlog_20261122_perl_literal_var_path_fp).
    assert_allow(
        "sanity_perl_pi_e",
        &["perl -pi -e 's/\\"0\\\\.2\\\\.578\\"/\\"0.2.579\\"/' m.json"],
        &[false, true],
    );
'''


def real_base() -> str:
    root = HERE.parent
    return subprocess.run(["git", "-C", str(root), "show", f"{PIN}:{REL.as_posix()}"],
                          check=True, capture_output=True, text=True).stdout


class LoosenAckable(unittest.TestCase):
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
        self.file = self.repo / REL
        self.file.parent.mkdir(parents=True)
        self.git("init", "-q", "-b", "main")
        self.base = real_base()
        self.assertIn(OLD, self.base, "anti-vacuity: the perl twin hunk exists at the base")
        self.assertIn("macro_rules!", self.base, "anti-vacuity: file has a macro template")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, after: str, msg: str) -> tuple[int, str]:
        self.file.write_text(self.base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn(REL.name, self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text(msg)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=120)
        return r.returncode, r.stdout + r.stderr

    def loosened(self) -> str:
        return self.base.replace(OLD, NEW)

    def test_red_noack_is_ordinary_finding(self) -> None:
        rc, out = self.scan(self.loosened(), "loosen perl twin\n")
        self.assertNotEqual(rc, 0, f"must block without a justification\n{out}")
        self.assertNotIn("undetermined", out.lower(),
                         f"must be an ordinary ackable finding, rc={rc}\n{out}")

    def test_red_ack_with_justification_passes(self) -> None:
        msg = ("loosen perl twin\n\n"
               f"test-weakening-justified: {REL.as_posix()}:assertion-removed - "
               "user ruling: in-place perl -pi twin is Allow again (3caada28f)\n")
        rc, out = self.scan(self.loosened(), msg)
        self.assertEqual(rc, 0, f"matching justification must accept\n{out}")

    def test_failopen_assertion_call_deleted_blocks(self) -> None:
        # Reclassified from "control": observed on the current gate, deleting the
        # whole check_control call from a surviving #[test] fn body in a file with
        # a macro_rules! template is reported CLEAN (rc 0) -- a genuine fail-open.
        after = self.base.replace(OLD, "")
        self.assertNotEqual(after, self.base, "anti-vacuity: the deletion applied")
        rc, out = self.scan(after, "drop perl twin\n")
        self.assertNotEqual(rc, 0, f"outright deletion must still block\n{out}")


if __name__ == "__main__":
    unittest.main()
