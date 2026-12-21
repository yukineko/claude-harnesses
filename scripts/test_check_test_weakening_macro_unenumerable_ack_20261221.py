#!/usr/bin/env python3
"""RED tests: human acknowledgement route for DELETING a macro-template test
file whose generated test names cannot be enumerated (user ruling 2026-12-21,
backlog 4c9b5b32 item 1).

Today scripts/weakening_macro_replaced.py raises `undetermined(... "cannot be
enumerated ...")`, which no `test-weakening-justified:` line can pass. Contract:

  test-weakening-justified: <deleted path>:macro-file-unenumerable - <reason>

acknowledges exactly that deleted file (gate exit 0). Cases:

  a. ack line present                      -> exit 0   (RED today)
  b. no ack line                           -> blocked, "cannot be enumerated"
  c. wrong path in the ack                 -> blocked
  d. wrong kind (macro-file-replaced)      -> blocked
  e. empty reason (`- ` / no ` - `)        -> blocked
  f. ack does not cover another finding    -> blocked (unrelated #[test] removed)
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
OLD_REL = "crates/demo/tests/verify_unenum.rs"
OTHER_REL = "crates/demo/tests/other.rs"

# Two repetition groups in one matcher: the gate cannot enumerate the names.
OLD = """\
macro_rules! weird {
    ($($a:ident),* ; $($b:ident),*) => {
        $( #[test] fn $a() { assert!(true); } )*
        $( #[test] fn $b() { assert!(true); } )*
    };
}

weird! { one, two ; three }
"""

OTHER_BASE = """\
#[test]
fn keep_me() {
    assert_eq!(1, 1);
}

#[test]
fn drop_me() {
    assert_eq!(2, 2);
}
"""

OTHER_WEAKENED = """\
#[test]
fn keep_me() {
    assert_eq!(1, 1);
}
"""


def ack(path: str = OLD_REL, kind: str = "macro-file-unenumerable",
        reason: str = "generated tests are covered elsewhere") -> str:
    return f"test-weakening-justified: {path}:{kind} - {reason}\n"


class MacroUnenumerableAck(unittest.TestCase):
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

    def scan(self, msg: str, weaken_other: bool = False):
        (self.repo / OLD_REL).write_text(OLD)
        (self.repo / OTHER_REL).write_text(OTHER_BASE)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "base")
        (self.repo / OLD_REL).unlink()
        if weaken_other:
            (self.repo / OTHER_REL).write_text(OTHER_WEAKENED)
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

    def test_a_ack_passes(self) -> None:
        rc, out = self.scan("delete\n\n" + ack())
        self.assertEqual(rc, 0, f"exact ack must pass\n{out}")

    def test_b_no_ack_blocks(self) -> None:
        rc, out = self.scan("delete\n")
        self.assertNotEqual(rc, 0, f"no ack must block\n{out}")
        self.assertIn("cannot be enumerated", out, out)

    def test_c_wrong_path_blocks(self) -> None:
        rc, out = self.scan("delete\n\n" + ack(path="crates/demo/tests/other_file.rs"))
        self.assertNotEqual(rc, 0, f"wrong path must block\n{out}")

    def test_d_wrong_kind_blocks(self) -> None:
        rc, out = self.scan("delete\n\n" + ack(kind="macro-file-replaced"))
        self.assertNotEqual(rc, 0, f"wrong kind must block\n{out}")

    def test_e1_empty_reason_with_dash_blocks(self) -> None:
        rc, out = self.scan("delete\n\n" + ack(reason=""))
        self.assertNotEqual(rc, 0, f"empty reason must block\n{out}")

    def test_e2_no_dash_blocks(self) -> None:
        line = f"test-weakening-justified: {OLD_REL}:macro-file-unenumerable\n"
        rc, out = self.scan("delete\n\n" + line)
        self.assertNotEqual(rc, 0, f"missing ' - reason' must block\n{out}")

    def test_f_ack_does_not_cover_other_findings(self) -> None:
        rc, out = self.scan("delete\n\n" + ack(), weaken_other=True)
        self.assertNotEqual(rc, 0, f"unrelated removed #[test] must stay blocked\n{out}")
        self.assertIn("other.rs", out, out)


if __name__ == "__main__":
    unittest.main()
