#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pins for backlog 4c9b5b32 item 105 (review 2bd0 F5): `env` whose COMMAND
//! word is not determined must not be Allow. Policy: docs/specs/blastguard-policy.md
//! line 39, "(b) 何を実行するか決まらないもの: ... コマンド語が変数や `$(…)`".
//!
//! Measured at 0c5b47d79 (2026-12-22): every bare sibling (`"$X"`, `"$X" -rf p`,
//! `$CMD arg`, `command "$X"`, `nice "$X"`, `exec "$X"`) is Ask, and every env
//! form below is already Ask or Deny. Item 105 is not reproducible at this rev;
//! these are pins, not a RED.
//!
//! DOES NOT PROVE: that `env -C -S "$X"` is parsed as -C taking -S as its value
//! (it is currently Deny via the `env -S` rule, which is stricter, not looser).

use blastguard::detect;
use blastguard::model::Decision;
use serde_json::json;

fn bash(cmd: &str) -> Decision {
    detect::detect("Bash", Some(&json!({ "command": cmd })))
}

fn assert_allow(cmd: &str) {
    let d = bash(cmd);
    assert!(matches!(d, Decision::Allow), "must be Allow, got {d:?} for: {cmd}");
}

fn assert_not_allow(cmd: &str) {
    let d = bash(cmd);
    assert!(!matches!(d, Decision::Allow), "must not be Allow, got {d:?} for: {cmd}");
}

fn assert_same_kind(env_form: &str, bare: &str) {
    let a = bash(env_form);
    let b = bash(bare);
    assert!(
        std::mem::discriminant(&a) == std::mem::discriminant(&b),
        "env form {env_form} => {a:?} must match bare {bare} => {b:?}"
    );
}

#[test]
fn bare_siblings_not_allow() {
    for c in [
        "\"$X\"", "\"$X\" -rf p", "$CMD arg", "command \"$X\"", "nice \"$X\"", "exec \"$X\"",
    ] {
        assert_not_allow(c);
    }
}

#[test]
fn env_plain_undetermined_command_matches_bare() {
    assert_same_kind("env \"$X\"", "\"$X\"");
    assert_same_kind("env \"$X\" -rf p", "\"$X\" -rf p");
    assert_same_kind("env FOO=1 \"$X\"", "\"$X\"");
    assert_same_kind("env -u A \"$X\"", "\"$X\"");
}

#[test]
fn env_c_and_unset_with_s_lookalike_not_allow() {
    assert_not_allow("env -C -S \"$X\"");
    assert_not_allow("env --unset -S \"$X\"");
}

#[test]
fn control_env_assignment_cargo_test_allow() {
    assert_allow("env FOO=1 cargo test");
}

#[test]
fn control_env_unset_ls_allow() {
    assert_allow("env -u A ls");
}

#[test]
fn control_env_chdir_ls_allow() {
    assert_allow("env -C /tmp ls");
}
