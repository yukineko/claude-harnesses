#!/usr/bin/env python3
"""RED tests: the macro-file-replaced ack route (user ruling 2026-12-12) must
also enumerate REPETITION templates, e.g. crates/session-master/tests/
verify3_0_1_7.rs:

    macro_rules! deny_feat {
        ($($name:ident => $cmd:expr;)*) => { $( #[test] fn $name() { ... } )* };
    }
    deny_feat! { a => "x"; b => "y"; }

Today the first parameter is only recognised as `$name:ident` followed by `,`
or `:`, so the gate answers the unackable "generated test names cannot be
enumerated" even when the replacement file carries every name.

  a. delete + replacement with ALL names + ack line -> exit 0, kind is the
     ackable macro-file-replaced (not "cannot be enumerated")
  b. control: replacement misses one generated name -> still blocked
  c. control: no ack line -> still blocked (exit 1, not 0)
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
OLD_REL = "crates/demo/tests/verify_rep.rs"
NEW_REL = "crates/demo/tests/replacement.rs"
ACK = (f"test-weakening-justified: {OLD_REL}:macro-file-replaced - "
       f"tests moved to {NEW_REL} as plain fns\n")

OLD = """\
fn denied_in_main(cmd: &str) {
    assert!(!cmd.is_empty());
}

fn allowed_in_main(cmd: &str) {
    assert!(!cmd.is_empty());
}

macro_rules! deny_feat {
    ($($name:ident => $cmd:expr;)*) => { $( #[test] fn $name() { denied_in_main($cmd); } )* };
}
macro_rules! red_allow_main {
    ($($name:ident => $cmd:expr;)*) => { $(
        #[test]
        fn $name() { allowed_in_main($cmd); }
    )* };
}

deny_feat! {
    control_one => "git push";
    control_two => "git merge x";
}

red_allow_main! {
    fp_three => "ls";
}
"""

NEW_FULL = """\
fn denied_in_main(cmd: &str) {
    assert!(!cmd.is_empty());
}

fn allowed_in_main(cmd: &str) {
    assert!(!cmd.is_empty());
}

#[test]
fn control_one() {
    denied_in_main("git push");
}

#[test]
fn control_two() {
    denied_in_main("git merge x");
}

#[test]
fn fp_three() {
    allowed_in_main("ls");
}
"""

NEW_MISSING = NEW_FULL.replace(
    '#[test]\nfn fp_three() {\n    allowed_in_main("ls");\n}\n', "")


class MacroReplacedRepetition(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.tmp = Path(os.path.realpath(td.name))
        home = self.tmp / "home"
        home.mkdir()
        self.env = {
            "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.com",
            "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.com",
            "HOME": str(home), "TMPDIR": str(self.tmp), "LC_ALL": "C",
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        }
        self.repo = self.tmp / "repo"
        (self.repo / "crates/demo/tests").mkdir(parents=True)
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env,
                              check=True, capture_output=True, text=True).stdout

    def scan(self, new_src: str, msg: str):
        (self.repo / OLD_REL).write_text(OLD)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "base")
        (self.repo / OLD_REL).unlink()
        (self.repo / NEW_REL).write_text(new_src)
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

    def test_a_full_replacement_with_ack_is_allowed(self) -> None:
        rc, out = self.scan(NEW_FULL, "replace\n\n" + ACK)
        self.assertNotIn("cannot be enumerated", out,
                         f"repetition template must be enumerable\n{out}")
        self.assertEqual(rc, 0, f"full replacement + ack must pass\n{out}")

    def test_a2_without_ack_hint_names_ackable_kind(self) -> None:
        rc, out = self.scan(NEW_FULL, "replace\n")
        self.assertEqual(rc, 1, f"ackable finding blocks with exit 1\n{out}")
        self.assertIn("macro-file-replaced", out, out)

    def test_b_missing_name_still_blocks_even_with_ack(self) -> None:
        rc, out = self.scan(NEW_MISSING, "replace\n\n" + ACK)
        self.assertNotEqual(rc, 0, f"missing fp_three must block\n{out}")

    def test_c_no_ack_still_blocks(self) -> None:
        rc, out = self.scan(NEW_FULL, "replace\n")
        self.assertNotEqual(rc, 0, f"no ack must block\n{out}")


if __name__ == "__main__":
    unittest.main()
