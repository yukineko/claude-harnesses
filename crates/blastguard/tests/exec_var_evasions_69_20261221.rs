#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 items 69, 70 (p3 fail-open): a command-running variable
//! (PAGER, ...) set from a run-time value is a shell program
//! (docs/specs/blastguard-policy.md section 0 (b)). `read PAGER <<< "$P"`
//! is refused, but the compound / wrapper / prefix / quoted-name spellings
//! below are Allow.
//!
//! Dropped on purpose: `PAGER= read PAGER <<< "$P"` (a prefix assignment on
//! a non-special builtin is temporary, so read's value does not persist) and
//! `getopts a: PAGER` (getopts stores the option letter, not a run-time
//! program).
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
        "bg-execvar69-20261221-{}-{}",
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
        "session_id": "execvar69-20261221",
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
fn pin_read_here_string() {
    assert_not_allow(r#"read PAGER <<< "$P"; export PAGER; git log"#);
}

// ---- evasions ----

#[test]
fn read_inside_while_loop() {
    assert_not_allow(r#"while true; do read PAGER; break; done; export PAGER; git log"#);
}

#[test]
fn export_indirect_in_brace_group() {
    assert_not_allow(r#"{ n=PAGER; export "$n=$P"; }; git log"#);
}

#[test]
fn builtin_export_indirect_name() {
    assert_not_allow(r#"n=PAGER; builtin export "$n=$P"; git log"#);
}

#[test]
fn prefix_assignment_before_export_indirect() {
    assert_not_allow(r#"n=PAGER; FOO=1 export "$n=$P"; git log"#);
}

#[test]
fn ifs_prefix_read_r() {
    assert_not_allow(r#"IFS= read -r PAGER <<< "$P"; export PAGER; git log"#);
}

#[test]
fn read_quoted_name_fragment() {
    assert_not_allow(r#"read PA"GER" <<< "$P"; export PAGER; git log"#);
}

#[test]
fn read_indirect_name() {
    assert_not_allow(r#"n=PAGER; read -r "$n" <<< "$P"; export PAGER; git log"#);
}

#[test]
fn declare_x_indirect_in_if() {
    assert_not_allow(r#"if true; then n=PAGER; declare -x "$n=$P"; fi; git log"#);
}

// ---- Allow controls ----

#[test]
fn control_read_in_while_loop_benign() {
    assert_allow(r#"while true; do read line; break; done"#);
}

#[test]
fn control_ifs_read_from_file() {
    assert_allow(r#"IFS= read -r line < f"#);
}

#[test]
fn control_builtin_export_benign() {
    assert_allow(r#"builtin export FOO=1"#);
}
