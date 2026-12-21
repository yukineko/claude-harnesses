#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review of blastguard (backlog 4c9b5b32 item 71): `textual_exec_var_extra`
//! splits a line into pieces at `&` and `|`, so a redirection containing
//! them (`<&3`, `>&2`, `2>&1`, `>|f`, `&>f`) cuts a `read` command in two
//! and the name after it is lost. bash and zsh set the name
//! (`read <&3 X` reads fd 3 into X). The non-Allow cases are evasions; the
//! Allow cases are controls.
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
        "bg-execvar-fdredir-20261221-{}-{}",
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
        "session_id": "execvar-fdredir-20261221",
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

// ---- evasions: a name after a redirection containing & or | ----

#[test]
fn read_dup_in_then_name() {
    assert_not_allow(r#"read <&3 PAGER; export PAGER; git log"#);
}

#[test]
fn read_r_dup_in_then_name() {
    assert_not_allow(r#"read -r <&3 PAGER; export PAGER; git log"#);
}

#[test]
fn read_dup_in_space_then_name() {
    assert_not_allow(r#"read <& 3 PAGER; export PAGER; git log"#);
}

#[test]
fn read_stderr_to_stdout_then_flag_then_name() {
    assert_not_allow(r#"read 2>&1 -r PAGER; export PAGER; git log"#);
}

#[test]
fn read_clobber_redirect_then_name() {
    assert_not_allow(r#"read >|f PAGER; export PAGER; git log"#);
}

#[test]
fn read_r_amp_redirect_then_name_then_input() {
    assert_not_allow(r#"read -r &>/dev/null PAGER < f; export PAGER; git log"#);
}

#[test]
fn mapfile_dup_in_then_name() {
    assert_not_allow(r#"mapfile -t <&3 PAGER; export PAGER; git log"#);
}

// ---- pin (expected non-Allow today) ----

#[test]
fn pin_read_name_then_dup_in() {
    assert_not_allow(r#"read PAGER <&3; export PAGER; git log"#);
}

// ---- controls ----

#[test]
fn control_read_r_line_dup_in() {
    assert_allow(r#"read -r line <&3"#);
}

#[test]
fn control_pipe_with_stderr_dup() {
    assert_allow(r#"ls 2>&1 | tee log"#);
}

#[test]
fn control_echo_to_stderr() {
    assert_allow(r#"echo a >&2"#);
}

#[test]
fn control_ls_amp_redirect() {
    assert_allow(r#"ls &>/dev/null"#);
}

#[test]
fn control_and_then_read() {
    assert_allow(r#"true && read -r line"#);
}

// ---- review bcf0 F1: escaped < / > before a real separator ----

#[test]
fn escaped_gt_amp_then_read_with_input() {
    assert_not_allow(r#"echo a\>&read PAGER < f; export PAGER; git log"#);
}

#[test]
fn escaped_gt_amp_then_read() {
    assert_not_allow(r#"echo a\>&read PAGER; export PAGER; git log"#);
}

#[test]
fn escaped_gt_pipe_after_quoted_var_then_read() {
    assert_not_allow(r#"echo "$P"\>|read PAGER; export PAGER; git log"#);
}

#[test]
fn escaped_lt_amp_then_read_with_input() {
    assert_not_allow(r#"echo a\<&read PAGER < f; export PAGER; git log"#);
}

#[test]
fn escaped_gt_pipe_after_assignment_word_then_read() {
    assert_not_allow(r#"echo a=\>|read PAGER; export PAGER; git log"#);
}

// ---- review bcf0 F2: redirection before the command word ----

#[test]
fn and_amp_redirect_before_read() {
    assert_not_allow(r#"true &&>/dev/null read PAGER < f; export PAGER; git log"#);
}

#[test]
fn or_redirect_before_read() {
    assert_not_allow(r#"true ||>f read PAGER < f; export PAGER; git log"#);
}

#[test]
fn semicolon_redirect_before_read() {
    assert_not_allow(r#"echo a; >f read PAGER < f; export PAGER; git log"#);
}

// ---- controls (Allow today) ----

#[test]
fn control_dup_out_space() {
    assert_allow(r#"echo a >& 2"#);
}

#[test]
fn control_clobber_no_space() {
    assert_allow(r#"ls >|log"#);
}

#[test]
fn control_single_quoted_redirect_text() {
    assert_allow(r#"echo 'a>&b'"#);
}
