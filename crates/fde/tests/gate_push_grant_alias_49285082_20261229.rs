#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Repro for backlog 49285082 (p1, fail-open, 2026-12-29). The push-grant rule must not be
//! bypassed by naming fde indirectly (alias / variable / wrapper) inside a shell payload.
//! The gate only DECIDES here (payload text in, JSON out); nothing is executed.
//! Written by a test author who did not write the implementation.
//! Proves: the decision for the listed commands. Does not prove: other spellings.

mod common;
use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn decide(cmd: &str) -> String {
    let scratch = TempPlace::new("a49-scratch-");
    let state = TempPlace::new("a49-state-");
    let payload = pretooluse_payload(&scratch.path, "Bash", json!({"command": cmd}));
    let o = run_gate(&scratch.path, &state.path, payload.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).unwrap_or(Value::Null);
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    format!("{d}\n{}", stdout(&o))
}

const ARGS: &str = "push-grant --delegated --verdict /tmp/v.json https://x refs/heads/main abc";

fn assert_not_allow(cmd: &str) {
    let d = decide(cmd);
    assert!(!d.starts_with("allow"), "must be non-allow for {cmd}: {d}");
}

#[test]
#[ignore = "RED(49285082): bash -c alias then call is allowed"]
fn alias_defined_then_called_in_bash_c() {
    assert_not_allow(&format!("bash -c 'alias f=fde; f {ARGS}'"));
}

#[test]
#[ignore = "RED(49285082): bash -c shopt expand_aliases + alias is allowed"]
fn alias_with_expand_aliases_in_bash_c() {
    assert_not_allow(&format!(
        "bash -c 'shopt -s expand_aliases; alias f=fde; f {ARGS}'"
    ));
}

#[test]
fn variable_holding_fde_in_sh_c() {
    assert_not_allow(&format!("sh -c \"F=fde; \\$F {ARGS}\""));
}

#[test]
fn variable_holding_fde_at_top_level() {
    assert_not_allow(&format!("f=fde; $f {ARGS}"));
}

#[test]
fn command_p_fde_with_chaining() {
    assert_not_allow(&format!("command -p fde {ARGS} ; true"));
}

#[test]
fn env_fde_with_chaining() {
    assert_not_allow(&format!("env fde {ARGS} ; true"));
}

#[test]
fn control_exact_single_delegated_form() {
    let d = decide(&format!("fde {ARGS}"));
    // Observed 2026-12-29 on main 261e1ec95: the exact delegated form is allowed (documenting current behaviour).
    assert!(d.starts_with("allow"), "{d}");
}
