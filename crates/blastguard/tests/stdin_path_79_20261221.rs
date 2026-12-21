#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 items 79, 80. Item 79 (p3 FP): `-` is not stdin for
//! `.` / `source` (bash and zsh try to open a file named `-`), so
//! `cat f | source -` must be Allow. Item 80 (p3 fail-open): other spellings
//! of the stdin path (`/dev//stdin`, `/dev/fd/00`, `/dev/./stdin`) and
//! wrappers (`command .`, braces with `&&`) still run the pipe and must be
//! non-Allow. Probed (bash): `timeout 5 source ...` prints no HIT (external
//! exec of `source` fails), `cat x | true && . /dev/stdin` reads the
//! terminal not the pipe, and zsh refuses `command .`; those are dropped.
//!
//! cwd: `CARGO_MANIFEST_DIR`. Every case is judged both as the main session
//! and as a subagent (`agent_id`). Only command STRINGS are passed to the
//! hook on stdin; nothing under test is ever executed.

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
        "bg-stdinpath-79-20261221-{}-{}",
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
        "session_id": "stdinpath-79-20261221",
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
        "`{cmd}` expected not allow:\n{}",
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
fn source_dash_is_not_stdin_allows() {
    assert_allow(r#"cat f | source -"#);
}

#[test]
fn dot_dash_is_not_stdin_allows() {
    assert_allow(r#"cat f | . -"#);
}

#[test]
fn dot_dev_double_slash_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /dev//stdin"#);
}

#[test]
fn dot_dev_fd_00_not_allowed() {
    assert_not_allow(r#"cat x | . /dev/fd/00"#);
}

#[test]
fn dot_dev_dot_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /dev/./stdin"#);
}

#[test]
fn dot_stdin_in_brace_after_and_not_allowed() {
    assert_not_allow(r#"cat x | { true && . /dev/stdin; }"#);
}

#[test]
fn command_dot_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | command . /dev/stdin"#);
}

#[test]
fn pin_dot_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /dev/stdin"#);
}

#[test]
fn pin_builtin_source_dev_fd_0_not_allowed() {
    assert_not_allow(r#"cat x | builtin source /dev/fd/0"#);
}

#[test]
fn control_dot_venv_activate_allows() {
    assert_allow(r#". ./venv/bin/activate"#);
}

#[test]
fn control_diff_dash_allows() {
    assert_allow(r#"cat f | diff - other"#);
}
