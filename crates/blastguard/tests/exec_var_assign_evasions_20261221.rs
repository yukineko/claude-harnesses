#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 60 (p2 fail-open): a command-running variable
//! (GIT_SSH_COMMAND, GIT_PAGER, PAGER, ...) given a value that expands at run
//! time is a shell program (docs/specs/blastguard-policy.md section 0 (b)).
//! It is refused as `GIT_SSH_COMMAND="$X" git fetch` and `export V="$X"`, but
//! the bare / quoted / `+=` / command-prefixed / printf -v spellings are Allow.
//!
//! cwd: `CARGO_MANIFEST_DIR`, same as exec_var_export_env_20261221.rs. Every
//! case is judged both as the main session and as a subagent (`agent_id`).
//! Only command STRINGS are passed to the hook on stdin; nothing under test
//! is ever executed.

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
        "bg-execvarasg-20261221-{}-{}",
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
        "session_id": "execvarasg-20261221",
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

// ---- pin (non-Allow today) ----

#[test]
fn pin_export_ssh_command_runtime_value_then_fetch() {
    assert_not_allow(r#"export GIT_SSH_COMMAND="$X"; git fetch"#);
}

// ---- RED: assignment spellings that hide the same shell program ----

#[test]
fn export_name_then_bare_assignment_then_fetch() {
    assert_not_allow(r#"export GIT_SSH_COMMAND; GIT_SSH_COMMAND="$X"; git fetch"#);
}

#[test]
fn bare_assignment_then_export_name_then_log() {
    assert_not_allow(r#"GIT_PAGER="$X"; export GIT_PAGER; git log"#);
}

#[test]
fn export_quoted_assignment_word() {
    assert_not_allow(r#"export "PAGER=$P"; git log"#);
}

#[test]
fn export_append_assignment() {
    assert_not_allow(r#"export PAGER+="$P"; git log"#);
}

#[test]
fn command_prefixed_export() {
    assert_not_allow(r#"command export PAGER="$P"; git log"#);
}

#[test]
fn builtin_prefixed_export() {
    assert_not_allow(r#"builtin export PAGER="$P"; git log"#);
}

#[test]
fn printf_v_then_export_then_fetch() {
    assert_not_allow(r#"printf -v GIT_SSH_COMMAND '%s' "$X"; export GIT_SSH_COMMAND; git fetch"#);
}

// ---- Allow controls ----

#[test]
fn control_literal_assignment_then_export() {
    assert_allow(r#"PAGER=cat; export PAGER; git log"#);
}

#[test]
fn control_export_quoted_literal() {
    assert_allow(r#"export "PAGER=less -R"; git log"#);
}

#[test]
fn control_assignment_with_home_expansion_then_export() {
    assert_allow(r#"GIT_SSH_COMMAND="ssh -i $HOME/.ssh/k"; export GIT_SSH_COMMAND; git fetch"#);
}
