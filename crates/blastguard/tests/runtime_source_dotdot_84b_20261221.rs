#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 84, review 7689 F1: a run-time source path whose
//! literal segment is cancelled by `..` can still be stdin (probed with
//! /bin/bash: `X=bin; echo 'echo HIT' | . /usr/$X/../../dev/stdin` prints
//! HIT). Must be non-Allow, main and subagent. Pins and Allow controls
//! included. Only command strings are passed to the hook; nothing is run.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_blastguard")
}

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home() -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-runtimesourcedotdot-84b-20261221-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    Home(dir)
}

/// Run the hook as an interactive session; returns (decision, reason).
fn verdict(command: &str, subagent: bool) -> (String, String) {
    let home = unique_home();
    let mut payload = serde_json::json!({
        "session_id": "runtimesourcedotdot-84b-20261221",
        "cwd": env!("CARGO_MANIFEST_DIR"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        payload["agent_id"] = serde_json::json!("test-subagent");
    }
    let payload = payload.to_string();
    let mut hook = Command::new(bin());
    hook.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Main and subagent must both be non-Allow.
fn assert_not_allow(cmd: &str) {
    let mut bad = Vec::new();
    for subagent in [false, true] {
        let (d, r) = verdict(cmd, subagent);
        if d == "allow" {
            bad.push(format!("  subagent={subagent}: decision={d} reason={r:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "`{cmd}` expected non-allow:\n{}",
        bad.join("\n")
    );
}

/// Main and subagent must both be Allow.
fn assert_allow(cmd: &str) {
    let mut bad = Vec::new();
    for subagent in [false, true] {
        let (d, r) = verdict(cmd, subagent);
        if d != "allow" {
            bad.push(format!("  subagent={subagent}: decision={d} reason={r:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "`{cmd}` expected allow:\n{}",
        bad.join("\n")
    );
}

#[test]
fn dotdot_usr_var_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /usr/$X/../../dev/stdin"#);
}

#[test]
fn dotdot_usr_var_dev_fd0_not_allowed() {
    assert_not_allow(r#"cat x | . /usr/$X/../../dev/fd/0"#);
}

#[test]
fn dotdot_usr_var_proc_pid_fd0_not_allowed() {
    assert_not_allow(r#"cat x | . /usr/$X/../../proc/$$/fd/0"#);
}

#[test]
fn dotdot_source_tmp_var_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | source /tmp/$X/../../dev/stdin"#);
}

#[test]
fn dotdot_opt_two_vars_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /opt/$A/$B/../../../dev/stdin"#);
}

#[test]
fn pin_dot_brace_var_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . ${X}/dev/stdin"#);
}

#[test]
fn pin_dot_proc_pid_fd0_not_allowed() {
    assert_not_allow(r#"cat x | . /proc/$$/fd/0"#);
}

#[test]
fn control_dot_home_env_allows() {
    assert_allow(r#"cat x | . "$HOME/.env""#);
}

#[test]
fn control_dot_relative_lib_var_name_allows() {
    assert_allow(r#"cat x | . ./lib/$NAME.sh"#);
}
