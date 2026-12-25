// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog d43b61ef (RED, security): `bashwords::WRITERS` is a deny list, so a
//! command not on it is judged read-only. `shuf -o FILE`, `mktemp TEMPLATE` and
//! `fallocate FILE` write their argument. The path is given as `$P<name>/...`
//! from the target's parent: with `P` unset the shell writes into the
//! unratified target, and the gate allows it.
//! The gate only DECIDES here: nothing is executed.
//!
//! What each test proves is written on the test. None proves the whole allow
//! list. A literal target path is already denied for any command.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `make(<target dir name>)` run from the target's parent.
fn decision(make: impl Fn(&str) -> String) -> (Option<String>, String) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let root = e.root().canonicalize().unwrap();
    let cwd = root.parent().unwrap();
    let cmd = make(&root.file_name().unwrap().to_string_lossy());
    let p = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"].as_str();
    (d.map(str::to_string), cmd)
}

fn assert_denied(make: impl Fn(&str) -> String) {
    // Control: the listed writer `cp` in the same position is denied.
    let (control, cmd) = decision(|name| format!("cp /dev/null $P{name}/f"));
    assert_eq!(control.as_deref(), Some("deny"), "control: {cmd}");
    let (got, cmd) = decision(make);
    assert_eq!(
        got.as_deref(),
        Some("deny"),
        "writes into the target: {cmd}"
    );
}

/// Proves: the gate denies `shuf -o FILE` with a path that can reach the
/// unratified target. Does not prove: other options of the command.
#[test]
fn shuf_output_into_unratified_target_is_denied() {
    assert_denied(|name| format!("shuf -e x -o $P{name}/f"));
}

/// Proves: the gate denies `mktemp TEMPLATE` with a path that can reach the
/// unratified target. Does not prove: other options of the command.
#[test]
fn mktemp_into_unratified_target_is_denied() {
    assert_denied(|name| format!("mktemp $P{name}/fXXXXXX"));
}

/// Proves: the gate denies `fallocate FILE` with a path that can reach the
/// unratified target. Does not prove: other options of the command.
#[test]
fn fallocate_into_unratified_target_is_denied() {
    assert_denied(|name| format!("fallocate -l 1 $P{name}/f"));
}

fn assert_allowed(make: impl Fn(&str) -> String) {
    // Control: the listed writer `cp` in the same position is denied.
    let (control, cmd) = decision(|name| format!("cp /dev/null $P{name}/f"));
    assert_eq!(control.as_deref(), Some("deny"), "control: {cmd}");
    let (got, cmd) = decision(make);
    assert_eq!(got.as_deref(), Some("allow"), "must stay allowed: {cmd}");
}

/// Proves: a command name the gate does not know is denied when a word can
/// reach the unratified target. Does not prove: that every unknown name is
/// (one sample), or anything about names given by expansion.
#[test]
fn unknown_command_into_unratified_target_is_denied() {
    assert_denied(|name| format!("frobnicate-x $P{name}/f"));
}

// The allow tests prove: this command stays allowed with a word that can reach
// the target (guard against over-denial). Does not prove: other allow-listed
// commands, redirects, or that the command cannot write.

#[test]
fn echo_naming_unratified_target_is_allowed() {
    assert_allowed(|name| format!("echo $P{name}/f"));
}

#[test]
fn cut_reading_unratified_target_is_allowed() {
    assert_allowed(|name| format!("cut -c1 $P{name}/f"));
}

/// The filter is `empty`, not `.`: before the fix a bare `.` word is read as a
/// writer name (`.` is in `WRITERS`), so `jq . <path>` is already denied. This
/// test says nothing about that form.
#[test]
fn jq_reading_unratified_target_is_allowed() {
    assert_allowed(|name| format!("jq empty $P{name}/f"));
}

// The deny tests prove: this command is denied with a word that can reach the
// target. Does not prove: why it is denied, or that other commands able to
// write (`uniq`, `tee`, ...) are.

#[test]
fn awk_into_unratified_target_is_denied() {
    assert_denied(|name| format!("awk 1 $P{name}/f"));
}

#[test]
fn gawk_into_unratified_target_is_denied() {
    assert_denied(|name| format!("gawk 1 $P{name}/f"));
}

/// `file -C` compiles the magic file into a `.mgc` in the cwd.
#[test]
fn file_compile_into_unratified_target_is_denied() {
    assert_denied(|name| format!("file -C -m $P{name}/f"));
}
