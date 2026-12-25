// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog de4422ca (security): an expansion in a `sed` file name position can
//! become an option even inside double quotes: `"$@"` and `"${a[@]}"` yield
//! SEVERAL words (`-i` plus a target file, GNU getopt permutation), and a single
//! word such as `"$F"` can be `-e<script with w>` (observed with GNU sed 4.9:
//! `F=-ewf3; sed -n p "$F"` writes `f3`). User ruling 2026-12-25 ("allow only
//! after `--`"): a file name word holding any expansion is read-only only when a
//! lone `--` comes before it. This includes `"$F"`, `"${F}"`, `"$1"` and `"$*"`.
//! The script word still must not hold an expansion or `w` / `W` / `e`, before
//! or after `--`. Also observes backlog b8fd0c0a: a word ending in a dangling
//! backslash after an earlier expansion (`"$F"\`).
//!
//! Proves: with an unratified target, the gate's verdict (deny / allow) for
//! exactly the command lines written below, run from the target's parent with
//! no parameter or variable defined in the command, and that `cp` into the
//! target from the same place is denied (the fixture target is guarded). The
//! gate only DECIDES here: nothing is executed.
//!
//! Does not prove: the deny reason; what `sed` really does (not run here); BSD
//! `sed`; `gsed`; globs in file names; quoted expansions turning into options of
//! commands other than `sed`; that the `"$F"\` denial comes from the
//! dangling-backslash check and not from another part of the gate (no mutation
//! was run against it).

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
        let name = root.file_name().unwrap().to_string_lossy().into_owned();
        format!("cp /dev/null ${{P}}{name}/f")
    });
    assert_eq!(control.as_deref(), Some("deny"), "control: {cmd}");
}

fn assert_verdict(command: &str, expected: &str) {
    assert_guarded();
    let (got, cmd) = decision(|_| command.to_string());
    assert_eq!(got.as_deref(), Some(expected), "command: {cmd}");
}

// ---- quoted expansions that yield several words: a write ----------------------

#[test]
fn deny_print_quoted_at() {
    assert_verdict("sed -n p \"$@\"", "deny");
}

#[test]
fn deny_print_quoted_array_at() {
    assert_verdict("sed -n p \"${a[@]}\"", "deny");
}

#[test]
fn deny_print_quoted_braced_at() {
    assert_verdict("sed -n p \"${@}\"", "deny");
}

/// Text on both sides: the middle parameters still become words of their own.
#[test]
fn deny_print_quoted_at_between_literals() {
    assert_verdict("sed -n p x\"$@\"y", "deny");
}

// ---- A quoted expansion without `--` can be an option: a write --------------

#[test]
fn deny_print_quoted_star() {
    assert_verdict("sed -n p \"$*\"", "deny");
}

#[test]
fn deny_print_quoted_variable() {
    assert_verdict("sed -n p \"$F\"", "deny");
}

#[test]
fn deny_print_quoted_braced_variable() {
    assert_verdict("sed -n p \"${F}\"", "deny");
}

#[test]
fn deny_print_quoted_positional() {
    assert_verdict("sed -n p \"$1\"", "deny");
}

// ---- After a lone `--` every word is an operand: read-only ------------------

#[test]
fn allow_print_quoted_variable_after_double_dash() {
    assert_verdict("sed -n p -- \"$F\"", "allow");
}

#[test]
fn allow_print_quoted_at_after_double_dash() {
    assert_verdict("sed -n p -- \"$@\"", "allow");
}

#[test]
fn allow_print_unquoted_variable_after_double_dash() {
    assert_verdict("sed -n p -- $F", "allow");
}

#[test]
fn allow_script_as_first_operand_after_double_dash() {
    assert_verdict("sed -n -- p \"$F\"", "allow");
}

// ---- `--` does not excuse an earlier expansion or the script word -----------

#[test]
fn deny_print_quoted_variable_before_double_dash() {
    assert_verdict("sed -n p \"$F\" -- x", "deny");
}

#[test]
fn deny_expanded_script_after_double_dash() {
    assert_verdict("sed -n -- \"$S\" f", "deny");
}

#[test]
fn deny_w_command_after_double_dash() {
    assert_verdict("sed -n -- 'w /tmp/x' \"$F\"", "deny");
}

#[test]
fn deny_s_w_flag_after_double_dash() {
    assert_verdict("sed -n -- 's/a/b/w /tmp/x' \"$F\"", "deny");
}

// ---- b8fd0c0a: dangling backslash after an earlier expansion ------------------

#[test]
fn guard_print_dangling_backslash_after_quoted_expansion() {
    assert_verdict("sed -n p \"$F\"\\", "deny");
}

#[test]
fn guard_print_dangling_backslash_after_braced_expansion_and_text() {
    assert_verdict("sed -n p \"${F}\"x\\", "deny");
}
