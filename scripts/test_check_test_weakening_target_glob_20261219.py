#!/usr/bin/env python3
"""RED repro (2026-12-19): check-test-weakening raises Undetermined (exit 2) for
a change that replaces ONE `hostile!(target_glob, ...)` invocation of a
`macro_rules!` test template with an explicit `#[test] fn target_glob()` of the
SAME name, in the real file
crates/blastguard/tests/non_shell_code_heredoc_failopen_probe_20261111.rs at
commit 3c8b0a32a (used here verbatim as the base; the file was later renamed).
No test is removed (count unchanged), so the gate must exit 0.

Observed gate output on the real edit (verbatim):
  check-test-weakening: undetermined — crates/blastguard/tests/non_shell_code_heredoc_failopen_probe_20261111.rs:
  #[test] inside a macro_rules! template in a file that exists at the base --
  the change is not one of the proven-safe shapes (invocation counting
  included), so removed generated tests cannot be ruled out
The SAME edit shape on `later_cat_dev_tcp` (line 307 at 2a8bb63ec) was accepted
("no unacknowledged test weakening"), as is
scripts/test_check_test_weakening_invocation_to_explicit_20261130.py. Changing
only the arguments of the target_glob invocation was Undetermined too.

HYPOTHESIS (unverified, from reading only): what differs from the accepted
shapes is that the invocation here spans a single line whose second argument
contains a string literal with `{DIR}/src/*.rs`, i.e. `/*` — the invocation
counter/comment stripper may read `/*` inside the string literal as the start
of a block comment, mis-counting invocations or swallowing the rest of the
file. later_cat_dev_tcp has no `/*` in its arguments. Not confirmed.

Convention: like its siblings, the target is a plain failing test (no
expectedFailure) until the gate is fixed.

Control (must hold today and after the fix):
  (a) removing the invocation with NO replacement -> non-zero

RED output (python3 -m pytest ... -q, observed 2026-12-19): see the commit
message / report; the target test fails with rc != 0 and the undetermined line.

Repro: python3 -m pytest scripts/test_check_test_weakening_target_glob_20261219.py -q
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"
REPO_ROOT = Path(__file__).resolve().parent.parent
BASE_REV = "3c8b0a32a"
REAL_PATH = "crates/blastguard/tests/non_shell_code_heredoc_failopen_probe_20261111.rs"

OLD_LINE = 'hostile!(target_glob, opener("cat > {DIR}/src/*.rs", "ls\\n"));\n'
EXPLICIT = """\
#[test]
fn target_glob() {
    let fx = Fixture::new("target_glob");
    let cmd = opener("cat > {DIR}/src/*.rs", "ls\\n");
    let (d, out) = fx.decision(&cmd);
    assert_eq!(d, "allow", "glob ruling; command {cmd:?}; got {out:?}");
}
"""


def real_base() -> str:
    return subprocess.run(["git", "-C", str(REPO_ROOT), "show", f"{BASE_REV}:{REAL_PATH}"],
                          check=True, capture_output=True, text=True).stdout


class TargetGlob(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twglob.")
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
        self.file = self.repo / REAL_PATH
        self.file.parent.mkdir(parents=True)
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def base(self, content: str) -> None:
        self.file.write_text(content)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")

    def change(self, content: str) -> None:
        self.file.write_text(content)
        self.git("add", "-A")
        self.assertIn("failopen_probe", self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")

    def scan(self) -> tuple[int, str]:
        msg = self.tmp / "msg.txt"
        msg.write_text("explicit target_glob test\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(msg)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    # ---- target (RED today: exit 2 Undetermined)
    def test_target_glob_invocation_to_same_named_explicit_test_passes(self) -> None:
        base = real_base()
        self.assertEqual(base.count(OLD_LINE), 1, "anti-vacuity: the invocation is in the base")
        self.base(base)
        after = base.replace(OLD_LINE, EXPLICIT)
        self.assertNotIn("hostile!(target_glob", after)
        self.assertIn("fn target_glob()", after)
        self.change(after)
        rc, out = self.scan()
        self.assertEqual(rc, 0, out)

    # ---- control (holds today and after the fix)
    def test_control_invocation_removed_without_replacement_not_clean(self) -> None:
        base = real_base()
        self.assertEqual(base.count(OLD_LINE), 1, "anti-vacuity: the invocation is in the base")
        self.base(base)
        self.change(base.replace(OLD_LINE, ""))
        rc, out = self.scan()
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
