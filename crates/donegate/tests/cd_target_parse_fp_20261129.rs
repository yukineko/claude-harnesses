// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! donegate false positive (2026-11-29): the stop gate reads the transcript's
//! Bash calls through `harness_core::attribution::session_written_paths`
//! (donegate links harness-core). Two literal `cd /abs/dir && ...` commands
//! came back Undetermined, which donegate turns into a BLOCK:
//!
//!  1. `cd /abs/dir && ...; grep -n "fn cd(" -A60 file | head; echo x > ...`
//!     -> "`cd -A60`: not a literal path". The compound command is untracked,
//!     so `fenced_paths` (harness-core `attribution/plan.rs`) dequotes the text
//!     and scans a flat token list (separators dropped); the `cd` inside grep's
//!     quoted pattern is a `cd` token, and the first following token that is
//!     not `--`/`-P`/`-L` (here grep's `-A60`) is taken as its operand.
//!  2. `cd /abs/dir && echo 'CDPATH=/x is a test row' > /abs/dir/notes.txt`
//!     -> "CDPATH is used in a form that is not a literal assignment". The
//!     `cdpath_entries` / `fenced_paths` guards are `command.contains("CDPATH")`
//!     on the raw text, so CDPATH inside quotes (data, not a variable use)
//!     counts as a use.
//!
//! The FP rows assert the write is determinable and placed at the real target;
//! the control rows must stay Undetermined (real unresolvable cd / real CDPATH
//! use) and pass today.

use harness_core::attribution::session_written_paths;
use harness_core::verdict::Determination;
use std::path::{Path, PathBuf};

fn line(v: serde_json::Value) -> String {
    let mut s = v.to_string();
    s.push('\n');
    s
}

fn transcript(dir: &Path, cwd: &Path, command: &str) -> PathBuf {
    let user = line(serde_json::json!({
        "type": "user", "message": {"role": "user", "content": "go"}
    }));
    let bash = line(serde_json::json!({
        "parentUuid": "p", "isSidechain": false, "cwd": cwd.to_string_lossy(),
        "message": {"model": "claude-opus-5", "id": "m-1", "type": "message",
            "role": "assistant",
            "content": [{"type": "tool_use", "id": "t1", "name": "Bash",
                "input": {"command": command}}]}
    }));
    let p = dir.join("t.jsonl");
    std::fs::write(&p, format!("{user}{bash}")).unwrap();
    p
}

/// Returns (tempdir guard, canonical abs dir `d` holding the existing write
/// targets, cwd).
fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let d = base.join("abs-dir");
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("out"), "").unwrap();
    std::fs::write(d.join("notes.txt"), "").unwrap();
    std::fs::write(d.join("file"), "foo\n").unwrap();
    let cwd = base.join("elsewhere");
    std::fs::create_dir_all(&cwd).unwrap();
    (tmp, d, cwd)
}

/// The write must be determinable and placed at `want`.
fn assert_write_at(command: &str, d: &Path, cwd: &Path, tmp: &Path, want: &Path) {
    let t = transcript(tmp, cwd, command);
    match session_written_paths(t.to_str().unwrap()) {
        Determination::Known(w) => {
            let all: Vec<&PathBuf> = w.bash.iter().chain(w.edited.iter()).collect();
            assert!(
                all.iter().any(|p| p.as_path() == want),
                "write not placed at {} (dir {}); got {all:?}",
                want.display(),
                d.display()
            );
        }
        Determination::Undetermined(u) => {
            panic!(
                "FP: `{command}` is Undetermined (donegate would BLOCK): {}",
                u.as_str()
            )
        }
    }
}

fn assert_undetermined(command: &str, cwd: &Path, tmp: &Path) {
    let t = transcript(tmp, cwd, command);
    match session_written_paths(t.to_str().unwrap()) {
        Determination::Undetermined(_) => {}
        Determination::Known(w) => panic!(
            "`{command}` must stay Undetermined, got Known(edited={:?}, bash={:?})",
            w.edited, w.bash
        ),
    }
}

/// The shape as first reported (`grep -A60` after a literal `cd`). Observed at
/// HEAD: this is already determinable, so it is NOT the trigger; it is kept as
/// a passing control. The trigger is a `cd` WORD inside another command's
/// quoted argument, directly before that command's flag (next test).
#[test]
fn control_grep_flag_after_literal_cd_is_already_determinable() {
    let (tmp, d, cwd) = fixture();
    let cmd = format!(
        "cd {} && grep -A60 foo file | head; echo x > {}/out",
        d.display(),
        d.display()
    );
    assert_write_at(&cmd, &d, &cwd, tmp.path(), &d.join("out"));
}

/// Real shape from the blocked subagent transcript:
/// `cd /abs && sed ...; grep -n "fn cd(" -A60 eval.rs | head`. Dequoted, the
/// pattern `fn cd(` yields the token `cd`; the scan joins tokens across
/// separators, so the next token `-A60` is read as that `cd`'s operand.
#[test]
// test-weakening-justified: RED repro, not a weakening
#[ignore = "RED(9b97392a): a `cd` word inside grep's quoted pattern makes the next flag (-A60) its operand"]
fn fp_cd_word_in_grep_pattern_then_flag_is_not_a_cd_operand() {
    let (tmp, d, cwd) = fixture();
    let cmd = format!(
        "cd {0} && sed -n 1,3p file; grep -n \"fn cd(\" -A60 file | head; echo x > {0}/out",
        d.display()
    );
    assert_write_at(&cmd, &d, &cwd, tmp.path(), &d.join("out"));
}

/// Quoted `CDPATH=...` text (data, not an assignment): the word-level scan in
/// `cdpath_entries` strips `CDPATH=` from the quoted word, sees a non-literal
/// value (spaces), and returns Err.
#[test]
// test-weakening-justified: RED repro, not a weakening
#[ignore = "RED(9b97392a): quoted `CDPATH=...` text is read as a non-literal CDPATH assignment"]
fn fp_quoted_cdpath_assignment_text_is_not_a_cdpath_use() {
    let (tmp, d, cwd) = fixture();
    let cmd = format!(
        "cd {} && echo 'CDPATH=/x is a test row' > {}/notes.txt",
        d.display(),
        d.display()
    );
    assert_write_at(&cmd, &d, &cwd, tmp.path(), &d.join("notes.txt"));
}

/// Quoted text that merely mentions CDPATH (no `=`): the `else if
/// w.contains("CDPATH")` arm returns Err("... not a literal assignment").
#[test]
// test-weakening-justified: RED repro, not a weakening
#[ignore = "RED(9b97392a): quoted text that mentions CDPATH is read as a CDPATH use"]
fn fp_quoted_cdpath_mention_is_not_a_cdpath_use() {
    let (tmp, d, cwd) = fixture();
    let cmd = format!(
        "cd {} && echo 'notes about CDPATH usage' > {}/notes.txt",
        d.display(),
        d.display()
    );
    assert_write_at(&cmd, &d, &cwd, tmp.path(), &d.join("notes.txt"));
}

#[test]
fn control_nonliteral_cd_target_stays_undetermined() {
    let (tmp, _d, cwd) = fixture();
    assert_undetermined(r#"cd "$X" && echo x > out"#, &cwd, tmp.path());
}

/// Observed at HEAD: a LITERAL `CDPATH=/y` is not Undetermined; by design
/// (`walk_cwd` doc) its entries are added as candidate cwds (widening). Pinned
/// so that a fix for the quoted-text rows does not start treating a real
/// literal assignment differently by accident.
#[test]
fn control_literal_cdpath_assignment_is_widened_not_undetermined() {
    let (tmp, _d, cwd) = fixture();
    let t = transcript(tmp.path(), &cwd, "CDPATH=/y; cd sub && echo x > out");
    assert!(matches!(
        session_written_paths(t.to_str().unwrap()),
        Determination::Known(_)
    ));
}

#[test]
fn control_exported_nonliteral_cdpath_stays_undetermined() {
    let (tmp, _d, cwd) = fixture();
    assert_undetermined("export CDPATH=$Z; cd sub && echo x > out", &cwd, tmp.path());
}
