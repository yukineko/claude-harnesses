#!/usr/bin/env python3
"""RED repro (2026-11-30): check-test-weakening still raises Undetermined (exit 2)
for the REAL shape of the invocation->explicit-test change, which the earlier
RED (test_check_test_weakening_invocation_to_explicit_20261130.py, colon
single-line `case!(name: "cmd");`) did not cover. Real shape
(crates/blastguard/tests/subagent_heredoc_fp_20261108.rs, branch fix-e2ec043d):
  1. invocations are comma-separated and multi-line:
       case!(
           name,
           assert_allow_both,
           "cmd"
       );
  2. the same change inserts one line `.env("CLAUDECODE", "1")` inside a helper
     method (`impl Fixture { fn decision ... }`) outside any template.

Observed gate output on the real file (verbatim):
  check-test-weakening: undetermined — crates/blastguard/tests/subagent_heredoc_fp_20261108.rs: #[test] inside a macro_rules! template in a file that exists at the base -- the change is not one of the proven-safe shapes (invocation counting included), so removed generated tests cannot be ruled out

User ruling 2026-11-30: gate false positive. The gate must not be changed by
this file; targets are plain failing tests until the gate is fixed.

Controls (must hold today and after the fix):
  (a) removing one multi-line invocation with NO replacement -> non-zero
  (b) replacing it with an explicit fn of a DIFFERENT name -> non-zero

Repro: python3 -m pytest scripts/test_check_test_weakening_invocation_to_explicit_realshape_20261130.py -q
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"

REPO_ROOT = "/Users/yuki/src/harness"
REAL_PATH = "crates/blastguard/tests/subagent_heredoc_fp_20261108.rs"
REAL_BASE_REV = "b17507e5e"
REAL_AFTER_WT = "/Users/yuki/src/.harness-worktrees/fix-e2ec043d-2"

HELPER_BASE = """\
struct Fixture {
    name: String,
}

impl Fixture {
    fn new(name: &str) -> Self {
        Fixture { name: name.to_string() }
    }

    fn decision(&self, command: &str) -> String {
        let mut cmd = Command::new("blastguard");
        cmd.env("HOME", "/h")
            .env_remove("TMPDIR")
            .arg(command);
        run(cmd)
    }

    fn assert_allow_both(&self, command: &str) {
        assert_eq!(self.decision(command), "allow");
    }
}

macro_rules! case {
    ($name:ident, $check:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fixture::new(stringify!($name)).$check($cmd);
        }
    };
    ($name:ident, $check:ident, $cmd:expr, ignore = $why:expr) => {
        #[test]
        #[ignore = $why]
        fn $name() {
            Fixture::new(stringify!($name)).$check($cmd);
        }
    };
}

"""

HELPER_EDITED = HELPER_BASE.replace(
    '        cmd.env("HOME", "/h")\n',
    '        cmd.env("HOME", "/h")\n            .env("CLAUDECODE", "1")\n',
)

INV_A = """\
case!(
    case_alpha,
    assert_allow_both,
    "echo a"
);
"""
INV_B = """\
// moved to an explicit test below
case!(
    case_beta,
    assert_allow_both,
    "echo b"
);
"""
EXPLICIT_B = """\
#[test]
fn case_beta() {
    let fx = Fixture::new("case_beta");
    assert_eq!(fx.decision("echo b"), "ask");
}
"""
EXPLICIT_OTHER = EXPLICIT_B.replace("case_beta", "case_gamma")


class RealShape(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twreal.")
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
        self.file = self.repo / "crates" / "c" / "tests" / "realshape.rs"

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def base(self, content: str) -> None:
        self.file.parent.mkdir(parents=True, exist_ok=True)
        self.file.write_text(content)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")

    def change(self, content: str) -> None:
        self.file.write_text(content)
        self.git("add", "-A")
        self.assertIn(self.file.name, self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")

    def scan(self) -> tuple[int, str]:
        msg = self.tmp / "COMMIT_EDITMSG"
        msg.write_text("move multi-line invocation to explicit test\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def _check(self, base: str, after: str) -> tuple[int, str]:
        self.base(base)
        self.change(after)
        return self.scan()

    # ---- R1: comma multi-line invocation -> same-named explicit fn
    def test_r1_multiline_comma_invocation_to_same_named_explicit_passes(self) -> None:
        base = HELPER_BASE + INV_A + "\n" + INV_B
        after = HELPER_BASE + INV_A + "\n" + EXPLICIT_B
        self.assertNotIn("case_beta,", after)
        self.assertIn("fn case_beta()", after)
        rc, out = self._check(base, after)
        self.assertEqual(rc, 0, out)

    # ---- R2: R1 plus a one-line non-test insertion in a helper outside templates
    def test_r2_r1_plus_helper_line_insertion_passes(self) -> None:
        base = HELPER_BASE + INV_A + "\n" + INV_B
        after = HELPER_EDITED + INV_A + "\n" + EXPLICIT_B
        self.assertIn('.env("CLAUDECODE", "1")', after)
        self.assertNotIn('.env("CLAUDECODE", "1")', base)
        rc, out = self._check(base, after)
        self.assertEqual(rc, 0, out)

    # ---- R3: the real file pair, only when the fix worktree index exists
    def test_r3_real_file_pair_passes(self) -> None:
        def show(*a: str) -> subprocess.CompletedProcess:
            return subprocess.run(["git", *a], capture_output=True, text=True)
        if not Path(REAL_AFTER_WT).is_dir():
            self.skipTest(f"{REAL_AFTER_WT} does not exist")
        b = show("-C", REPO_ROOT, "show", f"{REAL_BASE_REV}:{REAL_PATH}")
        a = show("-C", REAL_AFTER_WT, "show", f":{REAL_PATH}")
        if b.returncode != 0 or a.returncode != 0 or a.stdout == b.stdout:
            self.skipTest("real base/after pair unavailable (index gone or already committed)")
        self.file = self.repo / REAL_PATH
        self.base(b.stdout)
        self.file.write_text(a.stdout)
        self.git("add", "-A")
        rc, out = self.scan()
        self.assertEqual(rc, 0, out)

    # ---- R4: same change, but the repo also has other files defining
    # `macro_rules! case` (cross-file resolver context; the real crate has 7).
    # Observed on the real commit after the R1-R3 fix (exit 1, verbatim):
    #   [BLOCK] crates/blastguard/tests/subagent_heredoc_fp_20261108.rs: test-removed (invocations of test-generating macro case! 10 -> 9)
    OTHER_FILES = {
        "crates/c/tests/other_one.rs": HELPER_BASE + INV_A + "\n" + INV_A.replace("alpha", "one"),
        "crates/c/tests/other_two.rs": HELPER_BASE + INV_A.replace("alpha", "two"),
    }

    def _base_ctx(self, content: str) -> None:
        for rel, text in self.OTHER_FILES.items():
            p = self.repo / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text)
        self.base(content)

    def test_r4_cross_file_macro_context_passes(self) -> None:
        self._base_ctx(HELPER_BASE + INV_A + "\n" + INV_B)
        self.change(HELPER_EDITED + INV_A + "\n" + EXPLICIT_B)
        rc, out = self.scan()
        self.assertEqual(rc, 0, out)

    def test_r4_real_repo_context_passes(self) -> None:
        wt = "/Users/yuki/src/.harness-worktrees/fix-e2ec043d-3"
        def show(*a: str) -> subprocess.CompletedProcess:
            return subprocess.run(["git", *a], capture_output=True, text=True)
        a = show("-C", wt, "show", f":{REAL_PATH}") if Path(wt).is_dir() else None
        b = show("-C", wt, "show", f"HEAD:{REAL_PATH}") if a else None
        if not a or a.returncode != 0 or b.returncode != 0 or a.stdout == b.stdout:
            self.skipTest("real staged pair unavailable (worktree gone or already committed)")
        ls = show("-C", wt, "ls-tree", "--name-only", "HEAD", "crates/blastguard/tests/")
        for rel in ls.stdout.split():
            if rel.endswith(".rs") and rel != REAL_PATH:
                t = show("-C", wt, "show", f"HEAD:{rel}")
                if t.returncode == 0:
                    p = self.repo / rel
                    p.parent.mkdir(parents=True, exist_ok=True)
                    p.write_text(t.stdout)
        self.file = self.repo / REAL_PATH
        self.base(b.stdout)
        self.file.write_text(a.stdout)
        self.git("add", "-A")
        rc, out = self.scan()
        self.assertEqual(rc, 0, out)

    def test_control_r4_cross_file_removed_without_replacement_not_clean(self) -> None:
        self._base_ctx(HELPER_BASE + INV_A + "\n" + INV_B)
        self.change(HELPER_EDITED + INV_A)
        rc, out = self.scan()
        self.assertNotEqual(rc, 0, out)

    # ---- controls (hold today and after the fix)
    def test_control_a_multiline_invocation_removed_without_replacement_not_clean(self) -> None:
        rc, out = self._check(HELPER_BASE + INV_A + "\n" + INV_B, HELPER_BASE + INV_A)
        self.assertNotEqual(rc, 0, out)

    def test_control_b_replaced_by_explicit_fn_of_different_name_not_clean(self) -> None:
        rc, out = self._check(HELPER_BASE + INV_A + "\n" + INV_B,
                              HELPER_BASE + INV_A + "\n" + EXPLICIT_OTHER)
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
