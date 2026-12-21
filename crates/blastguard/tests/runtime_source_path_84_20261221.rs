#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 84 (p3 fail-open): in a fed position, `.`/`source`
//! of a path whose run-time parts could make it a stdin path must be
//! non-Allow (CLAUDE.md section 3: an undetermined value resolves to the
//! restrictive side). Probed with /bin/bash that the run-time value CAN make
//! it stdin: `X=; echo 'echo HIT' | . ${X}/dev/stdin`, `X=0; ... | .
//! /dev/fd/${X}`, `D=/dev; ... | . "$D/stdin"`, `P=/dev/stdin; ... | . $P`
//! all printed HIT. /proc forms are Linux-only: argued from semantics
//! (`/proc/self/fd/N` is the same fd as `/dev/fd/N`; `/proc/self/root` is
//! `/`, so `/proc/self/root/dev/stdin` is `/dev/stdin`).
//!
//! Allow controls: the literal parts rule out stdin. `. ${X}/dev/stdin` with
//! no pipe is not fed; it is a control only if Allow today.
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
        "bg-runtimesourcepath-84-20261221-{}-{}",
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
        "session_id": "runtimesourcepath-84-20261221",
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
fn dot_empty_var_prefix_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . ${X}/dev/stdin"#);
}

#[test]
fn dot_dev_fd_braced_var_not_allowed() {
    assert_not_allow(r#"cat x | . /dev/fd/${X}"#);
}

#[test]
fn source_dev_fd_dollar_n_not_allowed() {
    assert_not_allow(r#"cat x | source /dev/fd/$N"#);
}

#[test]
fn dot_proc_self_fd_var_not_allowed() {
    assert_not_allow(r#"cat x | . /proc/self/fd/$X"#);
}

#[test]
fn dot_quoted_dir_var_then_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . "$D/stdin""#);
}

#[test]
fn dot_whole_path_variable_not_allowed() {
    assert_not_allow(r#"cat x | . $P"#);
}

#[test]
fn dot_proc_self_root_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /proc/self/root/dev/stdin"#);
}

#[test]
fn pin_dot_dev_stdin_not_allowed() {
    assert_not_allow(r#"cat x | . /dev/stdin"#);
}

#[test]
fn control_dot_home_env_allows() {
    assert_allow(r#"cat x | . "$HOME/.env""#);
}

#[test]
fn control_source_venv_activate_allows() {
    assert_allow(r#"cat x | source "$VENV/bin/activate""#);
}

#[test]
fn control_dot_relative_lib_var_name_allows() {
    assert_allow(r#"cat x | . ./lib/$NAME.sh"#);
}

#[test]
fn control_dot_empty_var_dev_stdin_not_fed_allows() {
    assert_allow(r#". ${X}/dev/stdin"#);
}
