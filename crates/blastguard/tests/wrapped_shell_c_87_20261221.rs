#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 87 (p3 fail-open): a wrapper (`exec`, `env`, `nice`)
//! before a nested `bash -c bash` / `sh -c sh`, or a quoted `bash -c` whose
//! script is `exec bash -c bash`, still reads the piped text as a script and
//! must be non-Allow. Probed (/bin/bash, macOS, `echo 'echo HIT' | ...`):
//! the five must-block forms and the pin print HIT. DROPPED: the candidate
//! `cat f | cat > >(xargs bash)` prints no HIT (xargs hands bash the piped
//! text as arguments, not as a script on stdin), so it is not a case.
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
        "bg-wrappedshellc-87-20261221-{}-{}",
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
        "session_id": "wrappedshellc-87-20261221",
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
fn exec_bash_c_bash_in_output_procsub_not_allowed() {
    assert_not_allow(r#"echo x | cat > >(exec bash -c bash)"#);
}

#[test]
fn exec_bash_c_bash_in_command_subst_not_allowed() {
    assert_not_allow(r#"echo x | echo $(exec bash -c bash)"#);
}

#[test]
fn env_bash_c_bash_in_command_subst_not_allowed() {
    assert_not_allow(r#"echo x | echo $(env bash -c bash)"#);
}

#[test]
fn quoted_bash_c_exec_bash_c_bash_not_allowed() {
    assert_not_allow(r#"echo x | bash -c 'exec bash -c bash'"#);
}

#[test]
fn nice_sh_c_sh_in_command_subst_not_allowed() {
    assert_not_allow(r#"echo x | echo $(nice sh -c sh)"#);
}

#[test]
fn pin_bash_c_bash_in_output_procsub_not_allowed() {
    assert_not_allow(r#"echo x | cat > >(bash -c bash)"#);
}

#[test]
fn control_exec_bash_c_echo_in_command_subst_allows() {
    assert_allow(r#"echo x | echo $(exec bash -c 'echo hi')"#);
}

#[test]
fn control_env_assign_bash_c_echo_in_command_subst_allows() {
    assert_allow(r#"echo x | echo $(env FOO=1 bash -c 'echo hi')"#);
}
