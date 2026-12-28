#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 46272c14 (DoD-C6, 2026-12-28). `file <state>/x` and `cd <state> && file x` (pure reads) are denied while the same shape with `cat` is allowed.
//! The gate only DECIDES here (payload text in, JSON out); nothing is executed.
//! Written by a test author who did not write the implementation.
//! Proves: the decision for the listed commands. Does not prove: other spellings.

mod common;
use common::{pretooluse_payload, run_gate, stdout, Engagement, TempPlace};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn decide(cmd: &str) -> String {
    let scratch = TempPlace::new("c6-scratch-");
    let state = TempPlace::new("c6-state-");
    let s = state.path.display().to_string();
    let cmd = cmd.replace("{STATE}", &s);
    let payload = pretooluse_payload(&scratch.path, "Bash", json!({"command": cmd}));
    let o = run_gate(&scratch.path, &state.path, payload.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).unwrap_or(Value::Null);
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    format!("{d}\n{}", stdout(&o))
}

#[test]
#[ignore = "RED(46272c14): fde gate denies read-only file(1) on the state dir"]
fn file_on_state_path_from_outside_cwd_is_allowed() {
    let d = decide(r####"file {STATE}/x"####);
    assert!(
        d.starts_with("allow"),
        "read-only file(1): must be allowed: {}",
        d
    );
}

#[test]
#[ignore = "RED(46272c14): fde gate denies read-only file(1) on the state dir"]
fn cd_state_then_file_is_allowed() {
    let d = decide(r####"cd {STATE} && file x"####);
    assert!(
        d.starts_with("allow"),
        "read-only file(1) after cd: must be allowed: {}",
        d
    );
}

#[test]
fn control_cat_on_state_path_is_allowed() {
    let d = decide(r####"cat {STATE}/x"####);
    assert!(
        d.starts_with("allow"),
        "cat is read-only: must be allowed: {}",
        d
    );
}

#[test]
fn control_rm_in_state_is_denied() {
    let d = decide(r####"rm -rf {STATE}/x"####);
    assert!(
        !d.starts_with("allow"),
        "write into state dir: control must stay non-allow: {}",
        d
    );
}
