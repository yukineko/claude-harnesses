#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 5dbba811 (DoD-C6, 2026-12-28). `ls <state>/push-grants | grep -c x` (read-only) is denied as 'not writable by the model'.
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
fn ls_state_push_grants_piped_to_grep_is_allowed() {
    let d = decide(r####"ls {STATE}/push-grants | grep -c x"####);
    assert!(
        d.starts_with("allow"),
        "read-only listing: must be allowed: {}",
        d
    );
}

#[test]
fn control_removing_state_push_grants_is_denied() {
    let d = decide(r####"rm -rf {STATE}/push-grants"####);
    assert!(
        !d.starts_with("allow"),
        "write into state dir: control must stay non-allow: {}",
        d
    );
}
