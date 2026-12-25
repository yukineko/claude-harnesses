// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 912ff647 (security; user ruling 2026-12-25): an unquoted expansion
//! in a `sed` file name position (after the script word) splits into words after
//! expansion, and GNU getopt permutation can turn such a word into an option
//! (`-i`). The gate must judge it as a write. A quoted `"$F"` does not split but
//! is still one word that can be an option (`-e<script>`), so the later ruling
//! of 2026-12-25 (backlog de4422ca, "allow only after `--`") judges it a write
//! too unless a lone `--` comes before it. Observed with GNU sed 4.9:
//! `sed -n p f -i` edits in place. The gate only DECIDES here: nothing is
//! executed.
//!
//! Proves: with an unratified target, the gate's verdict (deny / allow) for
//! exactly the command lines written below, run from the target's parent with
//! `F` not defined in the command, and that `cp` into the target from the same
//! place is denied (the fixture target is guarded).
//!
//! Does not prove: the deny reason; that `sed` really edits in place (not run
//! here); other expansion forms (`${F}`, backquotes, loop forms other than the ones below, `$F`
//! inside a larger word, a trailing backslash, globs); `F` assigned in the
//! command; `gsed`; BSD `sed`.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};
use std::path::Path;

/// The gate's decision for `make(<canonical target root>)` run from the
/// target's parent.
fn decision(make: impl Fn(&Path) -> String) -> (Option<String>, String) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let root = e.root().canonicalize().unwrap();
    let cwd = root.parent().unwrap();
    let cmd = make(&root);
    let p = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"].as_str();
    (d.map(str::to_string), cmd)
}

/// Control: the listed writer `cp` into the target is denied.
fn assert_guarded() {
    let (control, cmd) = decision(|root| {
        let name = root.file_name().unwrap().to_string_lossy();
        format!("cp /dev/null ${{P}}{name}/f")
    });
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

// ---- quoted expansion as the file name without `--`: a write ----------------------

#[test]
fn deny_print_quoted_command_substitution() {
    assert_verdict("sed -n p \"$(ls)\"", "deny");
}

#[test]
fn deny_print_quoted_filename() {
    assert_verdict("sed -n p \"$F\"", "deny");
}

#[test]
fn deny_range_print_quoted_filename() {
    assert_verdict("sed -n 1,8p \"$F\"", "deny");
}

// ---- read-only forms: a quoted expansion after `--`, or a literal name ------------

#[test]
fn guard_print_quoted_command_substitution() {
    assert_verdict("sed -n p -- \"$(ls)\"", "allow");
}

#[test]
fn guard_print_quoted_filename() {
    assert_verdict("sed -n p -- \"$F\"", "allow");
}

#[test]
fn guard_range_print_quoted_filename() {
    assert_verdict("sed -n 1,8p -- \"$F\"", "allow");
}

#[test]
fn guard_print_literal_filename() {
    assert_verdict("sed -n p /tmp/x", "allow");
}

// ---- literal `for` loops: judged on the rewritten words ---------------------------

/// The verdict for `make(<absolute path of a file in the unratified target>)`.
fn assert_verdict_on_target_file(make: impl Fn(&str) -> String, expected: &str) {
    assert_guarded();
    let (got, cmd) = decision(|root| make(&root.join("README.md").to_string_lossy()));
    assert_eq!(got.as_deref(), Some(expected), "command: {cmd}");
}

/// Regression guard: the loop value `-i` lands before the target file.
#[test]
fn guard_for_value_in_place_before_target_file() {
    assert_verdict_on_target_file(
        |file| format!("for f in -i; do sed -n p $f {file}; done"),
        "deny",
    );
}

/// Regression guard: the loop value `-i` lands after the target file.
#[test]
fn guard_for_value_in_place_after_target_file() {
    assert_verdict_on_target_file(
        |file| format!("for f in -i; do sed -n p {file} $f; done"),
        "deny",
    );
}

/// Regression guard (already denied before the fix): a quoted loop value
/// holding `-i <file>` splits at the unquoted `$f`.
#[test]
fn guard_for_quoted_value_splitting_into_in_place() {
    assert_verdict_on_target_file(
        |file| format!("for f in \"-i {file}\"; do sed -n p $f; done"),
        "deny",
    );
}
