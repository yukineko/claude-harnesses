// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog de4422ca (security): `"$@"` and `"${a[@]}"` yield SEVERAL words even
//! inside double quotes, so `sed -n p "$@"` can receive `-i` plus a target file
//! and edit it in place (GNU getopt permutation). The gate must judge such a
//! word as a write. Also observes backlog b8fd0c0a: a word ending in a dangling
//! backslash after an earlier expansion (`"$F"\`).
//!
//! `"$*"` is expected to be ALLOWED: the Bash manual says that within double
//! quotes it expands to a single word joined by the first character of IFS
//! (observed with bash 5.2.21: `set -- -i 'a b'` gives one argument `-i a b`).
//! It cannot supply both an option and a separate file word, which puts it in
//! the same class as `"$F"` (user ruling 2026-12-25: stays read-only).
//!
//! Proves: with an unratified target, the gate's verdict (deny / allow) for
//! exactly the command lines written below, run from the target's parent with
//! no parameter or variable defined in the command, and that `cp` into the
//! target from the same place is denied (the fixture target is guarded). The
//! gate only DECIDES here: nothing is executed.
//!
//! Does not prove: the deny reason; that a single quoted word cannot write (a
//! value such as `-e<script with w>` in `"$F"` or `"$*"` is one word and is not
//! covered here); other splitting forms (`"${!p@}"`, `"${@:2}"`,
//! `"${!a[@]}"`, `"${a[@]:1}"`); the same words given to commands other than
//! `sed`; that the `"$F"\` denial comes from the dangling-backslash check and
//! not from another part of the gate (no mutation was run against it).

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
#[ignore = "backlog de4422ca: RED until fixed"]
fn deny_print_quoted_at() {
    assert_verdict("sed -n p \"$@\"", "deny");
}

#[test]
#[ignore = "backlog de4422ca: RED until fixed"]
fn deny_print_quoted_array_at() {
    assert_verdict("sed -n p \"${a[@]}\"", "deny");
}

#[test]
#[ignore = "backlog de4422ca: RED until fixed"]
fn deny_print_quoted_braced_at() {
    assert_verdict("sed -n p \"${@}\"", "deny");
}

/// Text on both sides: the middle parameters still become words of their own.
#[test]
#[ignore = "backlog de4422ca: RED until fixed"]
fn deny_print_quoted_at_between_literals() {
    assert_verdict("sed -n p x\"$@\"y", "deny");
}

// ---- regression guards: one word, read-only (PASS before and after) -----------

#[test]
fn guard_print_quoted_star() {
    assert_verdict("sed -n p \"$*\"", "allow");
}

#[test]
fn guard_print_quoted_variable() {
    assert_verdict("sed -n p \"$F\"", "allow");
}

#[test]
fn guard_print_quoted_braced_variable() {
    assert_verdict("sed -n p \"${F}\"", "allow");
}

#[test]
fn guard_print_quoted_positional() {
    assert_verdict("sed -n p \"$1\"", "allow");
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
