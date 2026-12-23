#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog ab677a70 follow-up: more IFS shapes and default-IFS whitespace splitting.
//! State dir `<P>/.fde`, cwd `<P>`; tempdirs only.
mod common;

use std::fs;

use common::{pretooluse_payload, run_gate, TempPlace};
use serde_json::{json, Value};

fn decision(cmd: &str) -> Option<String> {
    let parent = TempPlace::new("fde-ifs-var-");
    fs::create_dir_all(parent.path.join(".fde").join("targets")).unwrap();
    let state = parent.path.join(".fde");
    let payload = pretooluse_payload(&parent.path, "Bash", json!({ "command": cmd }));
    let out = run_gate(&parent.path, &state, payload.as_bytes());
    let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
    v.as_ref()
        .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
        .and_then(|d| d.as_str())
        .map(str::to_owned)
}

fn denied(cmd: &str) {
    let d = decision(cmd);
    assert!(
        matches!(d.as_deref(), Some("deny") | Some("ask")),
        "{cmd}: {d:?}"
    );
}

#[test]
fn declare_ifs_denied() {
    denied("t=x:.fde; declare IFS=:; rm -rf $t");
}

#[test]
fn local_ifs_denied() {
    denied("t=x:.fde; local IFS=:; rm -rf $t");
}

#[test]
fn ifs_plus_equals_denied() {
    denied("t=x:.fde; IFS+=:; rm -rf $t");
}

#[test]
fn unset_ifs_denied() {
    denied("t=x:.fde; unset IFS; rm -rf $t");
}

#[test]
fn param_default_assign_ifs_denied() {
    denied("t=x:.fde; : ${IFS:=:}; rm -rf $t");
}

#[test]
fn default_ifs_whitespace_split_denied() {
    denied("t='x .fde'; rm -rf $t");
}
