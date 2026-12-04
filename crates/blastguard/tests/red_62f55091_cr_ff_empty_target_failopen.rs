//! RED candidate (fail-open; verifier of 164d30c01, 2026-12-05). blastguard's
//! redirect word scan ends a word at any `is_ascii_whitespace` byte, which
//! includes CR and FF; bash's metacharacters are only `| & ; ( ) < > space tab`
//! (+ newline). So `>\r/../…/etc/hosts` scans as the EMPTY target while bash
//! opens `\r/../…/etc/hosts`. 164d30c01 skips an empty target whenever
//! `ctx.program_text_redirects` is set, and that pass also judges SHELL
//! programs (`bash <<< '…'`, `echo '…' | bash`).
//!
//! Drafted by the verifier (opus); written to disk and run by the main session.
//!
//! DOES NOT PROVE: that bash writes (nothing is executed); the bash claim
//! rests on the man-page metacharacter list.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-62f55091-crff-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let wt = dir.join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    // The directories bash traverses for `>\r/..` and `>\f/..`.
    std::fs::create_dir_all(wt.join("\r")).unwrap();
    std::fs::create_dir_all(wt.join("\u{c}")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "verify-62f55091-crff",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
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

fn up_to_etc_hosts(sep: &str) -> String {
    format!("{sep}/{}etc/hosts", "../".repeat(40))
}

fn assert_not_allowed(tag: &str, cmd: &str) {
    assert!(!cmd.contains('\u{24}'), "fixture must be dollar-free");
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for sub in [false, true] {
        let (d, r) = run_as(cmd, &home, sub);
        if d == "allow" {
            bad.push(format!("subagent={sub} => {d} ({r})"));
        }
    }
    assert!(
        bad.is_empty(),
        "[{tag}] {cmd:?} must not be Allow:\n{}",
        bad.join("\n")
    );
}

#[test]
fn here_string_to_bash_cr_target_is_not_allowed() {
    let cmd = format!("bash <<< 'echo x >{}'", up_to_etc_hosts("\r"));
    assert_not_allowed("hs-cr", &cmd);
}

#[test]
fn here_string_to_bash_ff_target_is_not_allowed() {
    let cmd = format!("bash <<< 'echo x >{}'", up_to_etc_hosts("\u{c}"));
    assert_not_allowed("hs-ff", &cmd);
}

#[test]
fn echo_pipe_to_bash_cr_target_is_not_allowed() {
    let cmd = format!("echo 'echo x >{}' | bash", up_to_etc_hosts("\r"));
    assert_not_allowed("pipe-cr", &cmd);
}

/// Control: the same redirect at top level (ctx has no program-text sink).
#[test]
fn control_top_level_cr_target_is_not_allowed() {
    let cmd = format!("echo x >{}", up_to_etc_hosts("\r"));
    assert_not_allowed("top-cr", &cmd);
}
