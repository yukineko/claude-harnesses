#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 6b55d1e5 (DoD-C6, 2026-12-28). `fde push-grant --help` and a `backlog add --notes` that merely contains the words are denied.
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
#[ignore = "RED(6b55d1e5): fde gate denies push-grant --help and a quoted mention"]
fn push_grant_help_piped_to_head_is_allowed() {
    let d = decide(r####"fde push-grant --help | head"####);
    assert!(
        d.starts_with("allow"),
        "help text only: must be allowed: {}",
        d
    );
}

#[test]
#[ignore = "RED(6b55d1e5): fde gate denies push-grant --help and a quoted mention"]
fn backlog_add_notes_mentioning_push_grant_is_allowed() {
    let d = decide(r####"backlog add --title t --notes "see fde push-grant in the docs""####);
    assert!(
        d.starts_with("allow"),
        "mention inside a quoted argument: must be allowed: {}",
        d
    );
}

#[test]
fn control_real_push_grant_invocation_stays_denied() {
    let d = decide(r####"fde push-grant --force"####);
    assert!(
        !d.starts_with("allow"),
        "real invocation: control must stay non-allow: {}",
        d
    );
}
