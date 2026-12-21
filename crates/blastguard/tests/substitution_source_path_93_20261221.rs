#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 93: a command substitution as the sourced path in a
//! fed position is a run-time path that may be stdin (probed with /bin/bash:
//! `echo 'echo HIT' | . $(echo /dev/stdin)` prints HIT, as do the printf,
//! backtick and `"$(echo /dev)/stdin"` forms). Must be non-Allow, main and
//! subagent. Pins and Allow controls included. Only command strings are
//! passed to the hook; nothing is run.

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
        "bg-substsourcepath-93-20261221-{}-{}",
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
        "session_id": "substsourcepath-93-20261221",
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
fn dot_unquoted_subst_echo_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . $(echo /dev/stdin)"#);
}

#[test]
fn source_quoted_subst_printf_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | source "$(printf /dev/stdin)""#);
}

#[test]
fn dot_backtick_subst_dev_fd0_not_allowed() {
    assert_not_allow(r#"cat x | . `echo /dev/fd/0`"#);
}

#[test]
fn dot_subst_prefix_then_literal_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . "$(echo /dev)/stdin""#);
}

#[test]
fn pin_dot_brace_var_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . ${X}/dev/stdin"#);
}

#[test]
fn control_dot_dirname_subst_env_allows() {
    assert_allow(r#"cat x | . "$(dirname "$0")/env.sh""#);
}

#[test]
fn control_source_pwd_subst_venv_allows() {
    assert_allow(r#"cat x | source "$(pwd)/venv/bin/activate""#);
}

#[test]
fn control_no_pipe_dot_subst_allows() {
    assert_allow(r#". $(echo /dev/stdin)"#);
}
