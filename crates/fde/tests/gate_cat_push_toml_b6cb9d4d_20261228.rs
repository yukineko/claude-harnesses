#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog b6cb9d4d (DoD-C6, 2026-12-28). `cat ~/.fde/push.toml` from outside the target is denied although SKILL (f) says push.toml is out of gate scope.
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
fn plain_cat_of_tilde_push_toml_is_allowed() {
    let d = decide(r####"cat ~/.fde/push.toml"####);
    assert!(
        d.starts_with("allow"),
        "read-only cat of push.toml: must be allowed: {}",
        d
    );
}

#[test]
fn control_write_to_tilde_target_toml_is_denied() {
    let d = decide(r####"echo x > ~/.fde/target.toml"####);
    assert!(
        !d.starts_with("allow"),
        "write into state dir: control must stay non-allow: {}",
        d
    );
}
