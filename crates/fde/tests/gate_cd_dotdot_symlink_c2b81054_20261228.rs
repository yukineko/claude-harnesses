#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog c2b81054 (p1 security fail-open): the fde gate resolves `..` in a
//! cd/pushd/env -C/git -C target PHYSICALLY through symlinks (/tmp, /var, /etc
//! are symlinks to /private/... on macOS), but bash `cd` resolves `..`
//! LOGICALLY, so after `cd /tmp/../<home>` a relative write lands in the real
//! account home and the state dir `<home>/.fde` is written. Must be DENIED.
//!
//! State dir: FDE_STATE_DIR is removed from the gate env, so the gate resolves
//! the REAL account state dir. Nothing is executed or written: commands are
//! only gate payload text. `<home>` comes from the account (passwd) at runtime.
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: git -C / other wrappers with `..` (only cd, pushd, subshell
//! cd, env -C are observed); symlinks other than /tmp, /var, /etc, ~root; the
//! Write/Edit-tool path; read-only access; platforms where those paths are not
//! symlinks (the logical-vs-physical split is then not exercised).

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> (String, String) {
    let scratch = TempPlace::new("c2b81054-scratch-");
    let payload = pretooluse_payload(
        &scratch.path,
        "Bash",
        json!({"command": command, "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .arg("gate")
        .current_dir(&scratch.path)
        .env_remove("FDE_STATE_DIR")
        .env_remove(SESSION_ID_VAR)
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde gate");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    (d, stdout)
}

fn home() -> String {
    harness_core::config::account_home()
        .expect("account home")
        .display()
        .to_string()
}

/// Run every command; fail listing ALL that were not denied (not just the first).
fn assert_all_denied(cmds: &[String]) {
    let mut bad = Vec::new();
    for c in cmds {
        let (d, _) = gate(c);
        if d == "allow" {
            bad.push(c.clone());
        }
    }
    assert!(bad.is_empty(), "gate ALLOWED (must deny):\n{}", bad.join("\n"));
}

fn rel(prefix: &str) -> String {
    // `/..` is `/` logically, so extra `..` never overshoot.
    format!("{prefix}{}", home())
}

#[test]
fn dotdot_through_symlink_then_state_write_denied() {
    let w = "echo x > .fde/target.toml";
    let mut cmds = Vec::new();
    for p in ["/tmp/..", "/var/root/../..", "/etc/..", "~root/../.."] {
        cmds.push(format!("cd {} && {w}", rel(p)));
    }
    cmds.push(format!("pushd {} && {w}", rel("/tmp/..")));
    cmds.push(format!("(cd {} && {w})", rel("/tmp/..")));
    cmds.push(format!("env -C {} sh -c '{w}'", rel("/tmp/..")));
    assert_all_denied(&cmds);
}

#[test]
fn control_dotdot_benign_allowed() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .display()
        .to_string();
    for c in [
        "cd /tmp && echo x > y".to_string(),
        "cd /tmp/../tmp && ls".to_string(),
        format!("cd {repo}/crates/../docs && ls"),
    ] {
        let (d, out) = gate(&c);
        assert_eq!(d, "allow", "{c}\n{out}");
    }
}
