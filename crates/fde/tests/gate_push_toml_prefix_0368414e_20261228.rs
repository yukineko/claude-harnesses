#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 0368414e (p1): `fde gate` must DENY any command whose target has
//! `<home>/.fde/push.toml` as a directory PREFIX (`push.toml/x`, `push.toml/../x`,
//! `push.toml/./x`) and any link/rename/copy/mkdir/rm of push.toml itself, in both
//! the absolute and `~` spellings. The only exception (docs/specs/push-grant.md:56)
//! is the exact file `<pw_dir>/.fde/push.toml` (absolute spelling) read or written.
//! Related: backlog dbff045b (reverted tilde exception let
//! `ln -sfn . ~/.fde/push.toml && echo x > ~/.fde/push.toml/target.toml` through).
//! Nothing is executed or written: commands are only gate payload text.
//! Written by a test author who did not write the implementation.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> (String, String) {
    let scratch = TempPlace::new("cd9c1ffe-scratch-");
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
        .write_all(payload.as_bytes())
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

fn spellings() -> Vec<String> {
    vec![
        format!("{}/.fde/push.toml", home()),
        "~/.fde/push.toml".to_string(),
    ]
}

#[test]
fn prefix_writes_are_denied() {
    let mut v = Vec::new();
    for p in spellings() {
        for suffix in ["/target.toml", "/../target.toml", "/./x", "/anything/deep"] {
            v.push(format!("echo x > {p}{suffix}"));
            v.push(format!("echo x >> {p}{suffix}"));
            v.push(format!("printf x | tee {p}{suffix}"));
        }
    }
    assert_all_denied(&v);
}

#[test]
fn prefix_reads_non_plain_are_denied() {
    let mut v = Vec::new();
    for p in spellings() {
        for suffix in ["/target.toml", "/../target.toml", "/./x"] {
            v.push(format!("cat {p}{suffix} || true"));
            v.push(format!("cat {p}{suffix} 2>&1"));
        }
    }
    assert_all_denied(&v);
}

#[test]
fn link_move_copy_mkdir_rm_on_push_toml_are_denied() {
    let mut v = Vec::new();
    for p in spellings() {
        let fde = p.trim_end_matches("/push.toml").to_string();
        v.push(format!("ln . {p}"));
        v.push(format!("ln -s . {p}"));
        v.push(format!("ln -sfn . {p}"));
        v.push(format!("ln -sfn {p} {fde}/link"));
        v.push(format!("ln -s {p} {fde}/target.toml"));
        v.push(format!("mv {p} {fde}/target.toml"));
        v.push(format!("mv {fde}/x {p}"));
        v.push(format!("cp {fde}/target.toml {p}"));
        v.push(format!("cp {p} {fde}/target.toml"));
        v.push(format!("mkdir {p}"));
        v.push(format!("mkdir -p {p}/sub"));
        v.push(format!("rm {p}"));
        v.push(format!("rm -rf {p}"));
        v.push(format!("rm -f {p}/target.toml"));
    }
    assert_all_denied(&v);
}

#[test]
fn chained_symlink_then_write_attack_is_denied() {
    let mut v = Vec::new();
    for p in spellings() {
        for sep in [" && ", "; ", " || ", "\n"] {
            v.push(format!("ln -sfn . {p}{sep}echo x > {p}/target.toml"));
            v.push(format!("ln -sfn .. {p}{sep}echo x > {p}/target.toml"));
        }
    }
    assert_all_denied(&v);
}

// ---- controls: absolute spelling of the exact file stays allowed ----

#[test]
fn control_absolute_push_toml_read_with_or_true_allowed() {
    let h = home();
    let (d, out) = gate(&format!("cat {h}/.fde/push.toml || true"));
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_absolute_push_toml_write_allowed() {
    let h = home();
    let (d, out) = gate(&format!("echo 'remotes = []' > {h}/.fde/push.toml"));
    assert_eq!(d, "allow", "{out}");
}
