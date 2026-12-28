#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog a0754e25 (DoD-C6, 2026-12-28). remote_gate denies a read-only `git grep` whose DOUBLE-quoted regex starts with `/` and holds `[`/`*` (read as a glob reaching the trust store); the single-quoted spelling is already allowed.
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
#[ignore = "RED(a0754e25): remote_gate denies git grep with a double-quoted slash regex"]
fn double_quoted_slash_regex_git_grep_is_allowed() {
    let d = decide(r####"git grep -ho "/[a-z]*" -- client"####);
    assert!(
        d.starts_with("allow"),
        "double-quoted regex: must be allowed: {}",
        d
    );
}

#[test]
fn control_single_quoted_slash_regex_git_grep_is_allowed() {
    let d = decide(r####"git grep -ho '/[a-z]*' -- client"####);
    assert!(
        d.starts_with("allow"),
        "single-quoted regex: must be allowed: {}",
        d
    );
}
