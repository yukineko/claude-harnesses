#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 items 67, 68 (p2 false positives): 0.2.1835's
//! textual_exec_var_extra reads text INSIDE QUOTES as commands (item 67:
//! `read PAGER` / `for EDITOR in` inside an echo or commit message) and reads
//! the `$A=$B` argument of printf as an assignment (item 68).
//!
//! cwd: `CARGO_MANIFEST_DIR`, same as exec_var_evasions_66_20261221.rs. Every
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
        "bg-execvarfp67-20261221-{}-{}",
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
        "session_id": "execvarfp67-20261221",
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

// ---- Allow: quoted text is data, not commands (item 67) ----

#[test]
fn echo_quoted_read_pager() {
    assert_allow(r#"echo "a; read PAGER""#);
}

#[test]
fn commit_message_pipe_read_editor() {
    assert_allow(r#"git commit -m "x | read EDITOR""#);
}

#[test]
fn log_grep_quoted_read_pager() {
    assert_allow(r#"git log --grep="x;read PAGER""#);
}

#[test]
fn commit_message_newline_read_pager() {
    assert_allow("git commit -m \"fix\nread PAGER from config\"");
}

#[test]
fn commit_message_for_editor_in_double_quoted() {
    assert_allow(r#"git commit -m "for EDITOR in $x""#);
}

#[test]
fn commit_message_for_editor_in_single_quoted() {
    assert_allow(r#"git commit -m 'for EDITOR in $x'"#);
}

// ---- Allow: printf format/arguments are not assignments (item 68) ----

#[test]
fn printf_format_with_assignment_shape() {
    assert_allow(r#"printf "$KEY=$VAL\n" >> notes.env"#);
}

#[test]
fn printf_percent_s_assignment_shape_arg() {
    assert_allow(r#"printf "%s\n" "$K=$V""#);
}

// ---- pins (non-Allow today; must stay non-Allow) ----

#[test]
fn pin_read_in_pipe_last_element() {
    assert_not_allow(r#"echo "$P" | read PAGER; export PAGER; git log"#);
}

#[test]
fn pin_export_indirect_name() {
    assert_not_allow(r#"n=PAGER; export "$n=$P"; git log"#);
}

#[test]
fn pin_printf_v_indirect_name() {
    assert_not_allow(r#"n=PAGER; printf -v "$n" %s "$P"; export PAGER; git log"#);
}
