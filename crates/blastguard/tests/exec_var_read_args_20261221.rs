#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review b197 of blastguard 0.2.1844 (backlog 4c9b5b32 items 69, 70):
//! `textual_exec_var_extra` stops reading `read` / `mapfile` arguments at a
//! redirection word, so a name after it is lost (`read -r < f PAGER` sets
//! PAGER in bash and zsh), and bundled short flags (`-rp`) are not
//! understood. The non-Allow cases are evasions; the Allow cases are
//! false-positive guards plus controls.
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
        "bg-execvar-readargs-20261221-{}-{}",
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
        "session_id": "execvar-readargs-20261221",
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

// ---- evasions: a name after a redirection word ----

#[test]
fn read_r_redirect_then_name() {
    assert_not_allow(r#"read -r < f PAGER; export PAGER; git log"#);
}

#[test]
fn read_redirect_then_name() {
    assert_not_allow(r#"read < f PAGER; export PAGER; git log"#);
}

#[test]
fn read_redirect_glued_then_name() {
    assert_not_allow(r#"read <f PAGER; export PAGER; git log"#);
}

#[test]
fn read_r_out_redirect_name_in_redirect() {
    assert_not_allow(r#"read -r >/dev/null PAGER < f; export PAGER; git log"#);
}

#[test]
fn mapfile_t_redirect_then_name() {
    assert_not_allow(r#"mapfile -t < f PAGER; export PAGER; git log"#);
}

#[test]
fn readarray_t_quoted_redirect_then_name() {
    assert_not_allow(r#"readarray -t < "$f" PAGER; export PAGER; git log"#);
}

#[test]
fn read_r_here_string_then_name() {
    assert_not_allow(r#"read -r <<< x PAGER; export PAGER; git log"#);
}

#[test]
fn read_redirect_then_flag_then_name() {
    assert_not_allow(r#"read < f -r PAGER; export PAGER; git log"#);
}

// ---- FP guards: bundled -rp consumes the prompt argument ----

#[test]
fn fp_read_rp_prompt_var() {
    assert_allow(r#"read -rp "$prompt" ans"#);
}

#[test]
fn fp_read_rp_prompt_interpolated() {
    assert_allow(r#"read -rp "Continue $x? " ans"#);
}

#[test]
fn fp_read_rsp_prompt_var() {
    assert_allow(r#"read -rsp "$msg" pw"#);
}

// ---- controls ----

#[test]
fn control_read_r_p_separate() {
    assert_allow(r#"read -r -p "$prompt" ans"#);
}

#[test]
fn control_read_r_line_from_file() {
    assert_allow(r#"read -r line < f"#);
}
