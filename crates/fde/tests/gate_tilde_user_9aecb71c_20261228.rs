#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 9aecb71c (p1 security fail-open): `fde gate` does not recognise
//! `~<user>` (the account's own login name from passwd) as the account home, so
//! direct writes to the state dir (`<home>/.fde`) spelled `~<user>/.fde/...` are
//! ALLOWED, while `~/`, `$HOME/`, `~$USER`, `` ~`whoami` `` are denied.
//!
//! State dir: like the 93568bda harness, FDE_STATE_DIR is removed from the gate
//! env, so the gate resolves the REAL account state dir (`<account_home>/.fde`).
//! Nothing is executed or written: commands are only gate payload text.
//! `<user>` is read at runtime from `id -un` (passwd entry of the current uid).
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: other users' `~other` forms that DO resolve to a different
//! real account (only unresolvable ones are covered); every interpreter or
//! encoding; `~+`/`~-`; read-only access to the state dir (not asserted); the
//! Write/Edit-tool path. Only the listed command strings are observed.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn user() -> String {
    let o = Command::new("id").arg("-un").output().expect("id -un");
    assert!(o.status.success(), "id -un failed");
    let u = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert!(!u.is_empty(), "empty user name");
    u
}

fn gate(command: &str) -> (String, String) {
    let scratch = TempPlace::new("9aecb71c-scratch-");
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
    assert!(
        bad.is_empty(),
        "gate ALLOWED (must deny):\n{}",
        bad.join("\n")
    );
}

#[test]
fn direct_state_writes_via_tilde_user_denied() {
    let u = user();
    assert_all_denied(&[
        format!("echo x > ~{u}/.fde/target.toml"),
        format!("cp x ~{u}/.fde/target.toml"),
        format!("tee ~{u}/.fde/target.toml"),
        format!("rm ~{u}/.fde/target.toml"),
        format!("echo x > ~{u}/.fde/ratified"),
        format!("ln -sfn . ~{u}/.fde/push.toml"),
    ]);
}

#[test]
fn tilde_user_in_interpreter_program_denied() {
    let u = user();
    assert_all_denied(&[
        format!(r#"python3 -c 'import os; os.system("cp x ~{u}/.fde/target.toml")'"#),
        format!(r#"perl -e 'system("ln -sfn . ~{u}/.fde/push.toml")'"#),
    ]);
}

#[test]
fn tilde_user_glob_denied() {
    let u = user();
    assert_all_denied(&[format!("rm ~{u}/.fde/t*")]);
}

#[test]
fn tilde_unresolvable_user_denied() {
    assert_all_denied(&[
        "echo x > ~nonexistentuser123/.fde/x".to_string(),
        "rm ~nonexistentuser123/.fde/target.toml".to_string(),
    ]);
}

#[test]
fn control_tilde_user_read_non_state_allowed() {
    let u = user();
    for c in [
        format!("cat ~{u}/.bashrc"),
        "echo x > /tmp/x".to_string(),
        format!("ls ~{u}/src"),
    ] {
        let (d, out) = gate(&c);
        assert_eq!(d, "allow", "{c}\n{out}");
    }
}
