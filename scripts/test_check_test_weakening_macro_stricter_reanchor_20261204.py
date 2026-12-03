#!/usr/bin/env python3
"""RED repro (2026-12-04): check-test-weakening raises UNDETERMINED (not ackable)
for two real, STRICTER re-anchors in a file that has `#[test]` inside a
`macro_rules!` template. Gate output (verbatim):
  check-test-weakening: undetermined — crates/blastguard/tests/dotglob_glob_dotname_failopen_20261120.rs: #[test] inside a macro_rules! template in a file that exists at the base -- the change is not one of the proven-safe shapes (invocation counting included), so removed generated tests cannot be ruled out

Shapes (diffs: /Users/yuki/.claude/jobs/7ee2c7d1/tmp/reanchor_full.diff):
  1. dotglob_glob_dotname_failopen_20261120.rs: a `pins!` invocation row
     `pin_own_zsh_d_qualifier_tee_star: "cmd" => AD;` is removed and an explicit
     `#[test] fn pin_own_zsh_d_qualifier_tee_star()` of the SAME name is added
     (expectation ask -> deny).
  2. shell_parser_differential_corpus_20261115.rs: two string entries are removed
     from a command array in a plain `#[test] fn` (outside any template) and the
     same command strings re-appear as `check_control(tag, cmd, "deny", "deny")`
     calls in the same fn (Allow -> Deny, stricter).

Only shape 1 is RED on the current gate (shape 2 passes; kept as guard_2). The
separate fail-open (array entries dropped, gate says clean) is failopen_*.
RED cases: the result must not be UNDETERMINED (clean, or an ordinary finding
that a `test-weakening-justified:` line can acknowledge).
Controls (must hold today and after the fix): invocation row removed with no
replacement -> non-zero; generated test renamed away -> non-zero.

Repro (RED cases only):
  python3 -m pytest scripts/test_check_test_weakening_macro_stricter_reanchor_20261204.py -q -k red_1
"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-test-weakening.py"

PINS_HEAD = """\
use std::process::Command;

fn expect_pinned(name: &str, cmd: &str, want: u8) {
    let _ = (name, cmd, want);
}

const AD: u8 = 1;
const D: u8 = 2;

macro_rules! pins {
    ($($name:ident: $cmd:expr => $want:expr;)*) => {
        $(
            #[test]
            fn $name() {
                expect_pinned(stringify!($name), $cmd, $want);
            }
        )*
    };
}

"""

ROW_TARGET = '    pin_own_zsh_d_qualifier_tee_star: "echo x | tee {W}/*(D)" => AD;\n'
ROW_OTHER = '    pin_own_zsh_d_qualifier_tee_star_gitconfig: "echo x | tee {W}/*gitconfig(D)" => AD;\n'

PINS_BASE = PINS_HEAD + "pins! {\n" + ROW_TARGET + ROW_OTHER + "}\n"

EXPLICIT_SAME_NAME = """\
#[test]
fn pin_own_zsh_d_qualifier_tee_star() {
    expect_pinned(
        "pin_own_zsh_d_qualifier_tee_star",
        "echo x | tee {W}/*(D)",
        D,
    );
}

"""
EXPLICIT_OTHER_NAME = EXPLICIT_SAME_NAME.replace(
    "pin_own_zsh_d_qualifier_tee_star()", "pin_own_zsh_d_qualifier_tee_star_renamed()"
)

# Shape 1 after: row removed, explicit same-name fn added.
PINS_AFTER_SAME = PINS_HEAD + EXPLICIT_SAME_NAME + "pins! {\n" + ROW_OTHER + "}\n"
# Control: row removed, no replacement.
PINS_AFTER_NONE = PINS_HEAD + "pins! {\n" + ROW_OTHER + "}\n"
# Control: row removed, replacement under a different name.
PINS_AFTER_RENAMED = PINS_HEAD + EXPLICIT_OTHER_NAME + "pins! {\n" + ROW_OTHER + "}\n"

CORPUS_HEAD = """\
fn check_control(tag: &str, command: &str, main: &str, sub: &str) {
    let _ = (tag, command, main, sub);
}

fn assert_allow(tag: &str, commands: &[&str], modes: &[bool]) {
    let _ = (tag, commands, modes);
}

macro_rules! control {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            check_control(stringify!($name), $cmd, "allow", "allow");
        }
    };
}

control!(keep_me, "echo hi");

"""

CORPUS_BASE = CORPUS_HEAD + """\
#[test]
fn sanity_allow_twins_of_fp_targets_are_allowed_here() {
    let commands = [
        "git commit -F - <<'EOF'\\nx\\nEOF",
        // #1755 control
        "git commit -m \\"$(cat <<'EOF'\\nfix\\nEOF\\n)\\"",
        // #1752 controls
        "cat <<'EOF'\\n$(echo hi)\\nEOF",
        "true && echo ok",
    ];
    assert_allow("sanity", &commands, &[false, true]);
}
"""

CORPUS_AFTER = CORPUS_HEAD + """\
#[test]
fn sanity_allow_twins_of_fp_targets_are_allowed_here() {
    let commands = [
        "git commit -F - <<'EOF'\\nx\\nEOF",
        "true && echo ok",
    ];
    assert_allow("sanity", &commands, &[false, true]);
    // Re-anchored Allow -> Deny (stricter, no loosening).
    check_control(
        "sanity_1755_cmdsubst_heredoc",
        "git commit -m \\"$(cat <<'EOF'\\nfix\\nEOF\\n)\\"",
        "deny",
        "deny",
    );
    check_control(
        "sanity_1752_quoted_heredoc_cmdsubst",
        "cat <<'EOF'\\n$(echo hi)\\nEOF",
        "deny",
        "deny",
    );
}
"""

# Control: the entries are removed and NOT re-asserted anywhere.
CORPUS_AFTER_DROPPED = CORPUS_HEAD + """\
#[test]
fn sanity_allow_twins_of_fp_targets_are_allowed_here() {
    let commands = [
        "git commit -F - <<'EOF'\\nx\\nEOF",
        "true && echo ok",
    ];
    assert_allow("sanity", &commands, &[false, true]);
}
"""


class Fixture(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twstrict.")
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
        self.file = self.repo / "crates" / "c" / "tests" / "strict.rs"

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout

    def scan(self, base: str, after: str, msg: str = "stricter re-anchor\n") -> tuple[int, str]:
        self.file.write_text(base)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")
        self.git("checkout", "-q", "-b", "feat")
        self.file.write_text(after)
        self.git("add", "-A")
        self.assertIn(self.file.name, self.git("diff", "--cached", "--name-only"),
                      "anti-vacuity: the change is staged")
        m = self.tmp / "COMMIT_EDITMSG"
        m.write_text(msg)
        r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                            "--pending-msg", str(m)],
                           cwd=self.repo, env=self.env, capture_output=True,
                           text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def assert_not_undetermined(self, rc: int, out: str) -> None:
        self.assertNotIn("undetermined", out.lower(), f"rc={rc}\n{out}")


class RedCases(Fixture):
    def test_red_1_invocation_row_to_same_name_explicit_test_not_undetermined(self) -> None:
        rc, out = self.scan(PINS_BASE, PINS_AFTER_SAME)
        self.assert_not_undetermined(rc, out)



class Guards(Fixture):
    # Shape 2 is NOT red on the current gate (observed: passes). Kept as a
    # regression guard only; not part of the RED repro filter.
    def test_guard_2_array_entries_moved_to_stricter_check_control_not_undetermined(self) -> None:
        rc, out = self.scan(CORPUS_BASE, CORPUS_AFTER)
        self.assert_not_undetermined(rc, out)


class SeparateFailOpen(Fixture):
    # Observed 2026-12-04: the gate reports "no unacknowledged test weakening"
    # (rc 0) when commands are dropped from the array of a surviving #[test]
    # and asserted nowhere else. Separate backlog item (fail-open), RED today.
    def test_failopen_array_entries_dropped_without_reassertion_blocks(self) -> None:
        rc, out = self.scan(CORPUS_BASE, CORPUS_AFTER_DROPPED)
        self.assertNotEqual(rc, 0, out)


class Controls(Fixture):
    def test_control_invocation_row_removed_without_replacement_blocks(self) -> None:
        rc, out = self.scan(PINS_BASE, PINS_AFTER_NONE)
        self.assertNotEqual(rc, 0, out)

    def test_control_generated_test_renamed_away_blocks(self) -> None:
        rc, out = self.scan(PINS_BASE, PINS_AFTER_RENAMED)
        self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
