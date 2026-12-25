// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 5f8ae200 (security): under an unknown cwd (`cd $X && ...`),
//! `bashwords::cwd::unk_verb` judges a command that is none of the listed verbs
//! as naming no write path. `mktemp TEMPLATE`, `shuf -o FILE`, `fallocate FILE`
//! and unknown commands can then write a relative path into an unratified
//! target. The gate only DECIDES here: nothing is executed.
//!
//! Each test states what it proves and what it does not. None proves the whole
//! allow list.
//!
//! The `export` and `sh -c` guards prove: the two samples `export FOO=bar` and
//! `sh -c 'git status'` stay allowed under an unknown cwd, so a fix that treats
//! unknown names as writers must not catch them. They do not prove: that other
//! builtins or shells are allowed, or that a write inside `sh -c` is denied.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `cmd` while an unratified target is registered. The
/// hook cwd is an empty directory outside the target: from inside it every Bash
/// call is denied, whatever the command.
fn decision(e: &Engagement, cmd: &str) -> Option<String> {
    let cwd = e.spec_dir.path.canonicalize().unwrap();
    let p = pretooluse_payload(&cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(&cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .map(str::to_string)
}

/// An unratified engagement whose fixture is shown to deny the listed writer
/// `cp` under an unknown cwd, so a verdict on another command is not vacuous.
fn engagement() -> Engagement {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let control = "cd $X && cp /dev/null f";
    assert_eq!(
        decision(&e, control).as_deref(),
        Some("deny"),
        "control: {control}"
    );
    e
}

fn assert_denied(cmd: &str) {
    let e = engagement();
    assert_eq!(
        decision(&e, cmd).as_deref(),
        Some("deny"),
        "must be denied: {cmd}"
    );
}

fn assert_allowed(cmd: &str) {
    let e = engagement();
    assert_eq!(
        decision(&e, cmd).as_deref(),
        Some("allow"),
        "must stay allowed: {cmd}"
    );
}

/// Proves: under an unknown cwd, a `mktemp` template given as a relative path is
/// denied. Does not prove: other options of `mktemp` (`-p`, `--tmpdir`), or the
/// template-less form.
#[test]
fn mktemp_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && mktemp fXXXXXX");
}

/// Proves: under an unknown cwd, `shuf -o` with a relative output file is
/// denied. Does not prove: the attached spellings (`-of`, `--output=f`), or
/// that the denial comes from the `-o` word rather than another operand.
#[test]
fn shuf_output_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && shuf -e x -o f");
}

/// Proves: under an unknown cwd, `fallocate` on a relative file is denied.
/// Does not prove: other options of `fallocate`.
#[test]
fn fallocate_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && fallocate -l 1 f");
}

/// Proves: under an unknown cwd, a command name the gate does not know is denied
/// when it has a relative operand. Does not prove: that every unknown name is
/// (one sample), or anything about names given by expansion.
#[test]
fn unknown_command_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && frobnicate-x f");
}

/// Regression guard. Proves: `cargo test -p fde` stays allowed under an unknown
/// cwd. Does not prove: other cargo subcommands, or other build tools.
#[test]
fn cargo_test_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && cargo test -p fde");
}

/// Regression guard. Proves: `ls` on a relative file stays allowed under an
/// unknown cwd. Does not prove: other options of `ls`.
#[test]
fn ls_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && ls f");
}

/// Regression guard. Proves: `cat` on a relative file stays allowed under an
/// unknown cwd. Does not prove: other read-only commands.
#[test]
fn cat_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && cat f");
}

/// Regression guard. Proves: `export FOO=bar` stays allowed under an unknown
/// cwd. Does not prove: other shell builtins.
#[test]
fn export_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && export FOO=bar");
}

/// Regression guard. Proves: `sh -c 'git status'` stays allowed under an unknown
/// cwd. Does not prove: other scripts passed to `sh -c`, or other shells.
#[test]
fn sh_c_git_status_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && sh -c 'git status'");
}
