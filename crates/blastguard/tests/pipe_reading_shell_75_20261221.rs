#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 75 (p3 fail-open): docs/specs/blastguard-policy.md
//! section 0 (b) refuses a pipe into a shell, but a shell that reads the pipe
//! from inside `${x:-$(bash)}`, a `$(x=1 bash)` prefix assignment, `<(bash)`,
//! a `$(echo ")" ; bash)` substitution or a `case` arm in a `-c` program is
//! Allow today (each confirmed to read the pipe in real bash). The evasions
//! must be non-Allow; the pin is non-Allow today; the controls are Allow today.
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
        "bg-pipeshell-75-20261221-{}-{}",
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
        "session_id": "pipeshell-75-20261221",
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

// ---- evasions: a shell reads the pipe from inside another construct ----

#[test]
fn param_default_substitution_bash() {
    assert_not_allow(r#"cat x | echo ${x:-$(bash)}"#);
}

#[test]
fn substitution_prefix_assignment_bash() {
    assert_not_allow(r#"cat x | echo $(x=1 bash)"#);
}

#[test]
fn process_substitution_bash() {
    assert_not_allow(r#"cat x | cat <(bash)"#);
}

#[test]
fn substitution_quoted_paren_then_bash() {
    assert_not_allow(r#"cat x | echo $(echo ")" ; bash)"#);
}

#[test]
fn bash_c_case_arm_bash() {
    assert_not_allow(r#"cat x | bash -c 'case x in x) bash;; esac'"#);
}

#[test]
fn bash_c_prefix_assignment_bash() {
    assert_not_allow(r#"cat x | bash -c 'x=1 bash'"#);
}

// ---- pin: non-Allow today ----

#[test]
fn pin_echo_command_substitution_bash() {
    assert_not_allow(r#"cat x | echo $(bash)"#);
}

// ---- controls: Allow today ----

#[test]
fn control_substitution_command_v_git() {
    assert_allow(r#"cat x | echo $(command -v git)"#);
}

#[test]
fn control_grep_substitution_whoami() {
    assert_allow(r#"cat x | grep "$(whoami)""#);
}

#[test]
fn control_pipe_into_bash_c_echo_hi() {
    assert_allow(r#"cat x | bash -c 'echo hi'"#);
}
