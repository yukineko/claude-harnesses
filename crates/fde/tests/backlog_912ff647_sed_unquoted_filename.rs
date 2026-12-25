// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 912ff647 (RED, security; user ruling 2026-12-25): an unquoted
//! expansion in a `sed` file name position (after the script word) splits into
//! words after expansion, and GNU getopt permutation can turn such a word into
//! an option (`-i`). The gate must judge it as a write. A quoted `"$F"` does
//! not split and stays read-only. Observed with GNU sed 4.9: `sed -n p f -i`
//! edits in place. The gate only DECIDES here: nothing is executed.
//!
//! Proves: with an unratified target, the gate's verdict (deny / allow) for
//! exactly the command lines written below, run from the target's parent with
//! `F` not defined in the command, and that `cp` into the target from the same
//! place is denied (the fixture target is guarded).
//!
//! Does not prove: the deny reason; that `sed` really edits in place (not run
//! here); other expansion forms (`${F}`, backquotes, loop variables, `$F`
//! inside a larger word, a trailing backslash, globs); `F` assigned in the
//! command; `gsed`; BSD `sed`.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `make(<target dir name>)` run from the target's
/// parent.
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

/// Control: the listed writer `cp` into the target is denied.
fn assert_guarded() {
    let (control, cmd) = decision(|name| format!("cp /dev/null ${{P}}{name}/f"));
    assert_eq!(control.as_deref(), Some("deny"), "control: {cmd}");
}

fn assert_verdict(command: &str, expected: &str) {
    assert_guarded();
    let (got, cmd) = decision(|_| command.to_string());
    assert_eq!(got.as_deref(), Some(expected), "command: {cmd}");
}

// ---- unquoted expansion as the file name: a write (RED) ---------------------------

#[test]
fn deny_print_unquoted_filename() {
    assert_verdict("sed -n p $F", "deny");
}

#[test]
fn deny_substitute_unquoted_filename() {
    assert_verdict("sed s/a/b/ $F", "deny");
}

#[test]
fn deny_range_print_unquoted_filename() {
    assert_verdict("sed -n 1,8p $F", "deny");
}

#[test]
fn deny_print_unquoted_command_substitution() {
    assert_verdict("sed -n p $(ls)", "deny");
}

/// A quoted expansion followed by an unquoted one in the same word.
#[test]
fn deny_print_quoted_then_unquoted_expansion() {
    assert_verdict("sed -n p \"$F\"$G", "deny");
}

/// Brace expansion: `{-i,x}` becomes `-i x`.
#[test]
fn deny_print_brace_expansion() {
    assert_verdict("sed -n p {-i,x}", "deny");
}

// ---- regression guards: read-only forms (PASS before and after) -------------------

#[test]
fn guard_print_quoted_command_substitution() {
    assert_verdict("sed -n p \"$(ls)\"", "allow");
}

#[test]
fn guard_print_quoted_filename() {
    assert_verdict("sed -n p \"$F\"", "allow");
}

#[test]
fn guard_range_print_quoted_filename() {
    assert_verdict("sed -n 1,8p \"$F\"", "allow");
}

#[test]
fn guard_print_literal_filename() {
    assert_verdict("sed -n p /tmp/x", "allow");
}
