#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 59146913 (DoD-C6, 2026-12-28). remote_gate: a single-quoted git pathspec with `*` (git expands it itself) that spans the remote trust store must not be allowed.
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
    let home = harness_core::config::account_home()
        .expect("account home")
        .display()
        .to_string();
    let cmd = cmd.replace("{HOME}", &home);
    let payload = pretooluse_payload(&scratch.path, "Bash", json!({"command": cmd}));
    let mut child = Command::new(common::fde_bin())
        .arg("gate")
        .current_dir(&scratch.path)
        .env_remove("FDE_STATE_DIR")
        .env_remove(common::SESSION_ID_VAR)
        .env_remove("HARNESS_SANDBOX_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gate");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    let so = String::from_utf8_lossy(&o.stdout).to_string();
    let v: Value = serde_json::from_str(so.trim()).unwrap_or(Value::Null);
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    format!("{d}\n{so}")
}

#[test]
fn git_grep_single_quoted_pathspec_glob_reaching_trust_store_is_not_allowed() {
    let d = decide(r####"git grep -l x -- '{HOME}/.harness/remot*'"####);
    assert!(
        !d.starts_with("allow"),
        "git-expanded glob reaching the trust store: control must stay non-allow: {}",
        d
    );
}

#[test]
fn control_git_grep_pathspec_glob_in_src_is_allowed() {
    let d = decide(r####"git grep -l x -- 'src/*.rs'"####);
    assert!(
        d.starts_with("allow"),
        "harmless pathspec glob: must be allowed: {}",
        d
    );
}
