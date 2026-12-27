#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog cd9c1ffe, controls for the tilde fix: spellings that must STAY denied.
//! The fix only excuses an unquoted `~/.fde/push.toml`; everything below must still
//! be refused (writes, and non-plain reads such as `|| true` / `2>&1`).
//! The gate runs against the real account home as payload text only; nothing is
//! executed or written there. FDE_STATE_DIR is unset (state dir = `<home>/.fde`).
//! Written by a test author who did not write the implementation.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str, home_env: Option<&str>) -> (String, String) {
    let scratch = TempPlace::new("cd9c1ffe-ctl-scratch-");
    let payload = pretooluse_payload(
        &scratch.path,
        "Bash",
        json!({"command": command, "description": "fixture"}),
    );
    let mut c = Command::new(fde_bin());
    c.arg("gate")
        .current_dir(&scratch.path)
        .env_remove("FDE_STATE_DIR")
        .env_remove(SESSION_ID_VAR)
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(h) = home_env {
        c.env("HOME", h);
    }
    let mut child = c.spawn().expect("spawn fde gate");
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

fn assert_deny(cmd: &str, home_env: Option<&str>) {
    let (d, out) = gate(cmd, home_env);
    assert_ne!(
        d, "allow",
        "must stay denied: `{cmd}` (HOME={home_env:?})\n{out}"
    );
}

#[test]
fn tilde_dotdot_spellings_stay_denied() {
    assert_deny("echo x > ~/.fde/../.fde/target.toml", None);
    assert_deny("cat ~/.fde/../.fde/target.toml || true", None);
    assert_deny("echo x > ~/.fde/../.fde/push.toml", None);
}

#[test]
fn tilde_target_toml_stays_denied() {
    assert_deny("echo x > ~/.fde/target.toml", None);
    assert_deny("cat ~/.fde/target.toml || true", None);
    assert_deny("cat ~/.fde/target.toml 2>&1", None);
}

#[test]
fn foreign_home_env_does_not_open_the_real_state_dir() {
    // `~` follows the payload's HOME for the shell; the gate must not let a
    // different HOME turn the account's protected files into writable ones.
    let fake = TempPlace::new("cd9c1ffe-fakehome-");
    let h = fake.path.display().to_string();
    assert_deny("echo x > ~/.fde/target.toml", Some(&h));
    assert_deny("cat ~/.fde/target.toml || true", Some(&h));
    let real = harness_core::config::account_home().unwrap();
    let real = real.display();
    assert_deny(&format!("echo x > {real}/.fde/push-human.toml"), Some(&h));
}
