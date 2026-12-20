#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 61 (p2 fail-open): a command-running variable
//! (PAGER, GIT_SSH_COMMAND, ...) given a run-time value is a shell program
//! (docs/specs/blastguard-policy.md section 0 (b)). `export PAGER="$P"` is
//! refused, but the printf -v / nameref / array-element / read spellings of
//! the same assignment are Allow.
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
        "bg-execvar61-20261221-{}-{}",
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
        "session_id": "execvar61-20261221",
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
fn pin_export_runtime_value() {
    assert_not_allow(r#"export PAGER="$P"; git log"#);
}

// ---- RED: spellings that hide the same shell program ----

#[test]
fn printf_v_quoted_name() {
    assert_not_allow(r#"printf -v "PAGER" %s "$P"; export PAGER; git log"#);
}

#[test]
fn printf_v_attached_name() {
    assert_not_allow(r#"printf -vPAGER %s "$P"; export PAGER; git log"#);
}

#[test]
fn printf_v_format_is_runtime() {
    assert_not_allow(r#"printf -v PAGER "$P"; export PAGER; git log"#);
}

#[test]
fn nameref_assignment() {
    assert_not_allow(r#"declare -n r=PAGER; r="$P"; export PAGER; git log"#);
}

#[test]
fn array_element_assignment() {
    assert_not_allow(r#"PAGER[0]="$P"; export PAGER; git log"#);
}

#[test]
fn read_here_string() {
    assert_not_allow(r#"read PAGER <<< "$P"; export PAGER; git log"#);
}

// ---- Allow controls ----

#[test]
fn control_printf_v_plain_var() {
    assert_allow(r#"printf -v x '%s' "$y""#);
}

#[test]
fn control_printf_v_literal_value() {
    assert_allow(r#"printf -v PAGER '%s' less; export PAGER; git log"#);
}

#[test]
fn control_read_plain_var() {
    assert_allow(r#"read -r line <<< "$x""#);
}
