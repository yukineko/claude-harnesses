#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Rework pins for backlog ad84b715 (2026-11-30): a `git apply ... < patch`
//! line inside a multi-line quoted argument (a commit message) is text, and the
//! parser, not a quote-toggle heuristic, tells that text from a command.
//!
//! Each of these, followed by a real `git apply < patch` line, must NOT be
//! Allow: the quote-looking text before it is not a multi-line string literal,
//! so the reader line is a command.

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
        "bg-rework-ad84-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

/// The permission decision of `command` as the hook returns it.
fn decision(tag: &str, command: &str) -> (String, String) {
    let home = unique_home(tag);
    let p = serde_json::json!({
        "session_id": "bg-rework-ad84-20261130",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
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

fn assert_not_allow(tag: &str, command: &str) {
    let (d, why) = decision(tag, command);
    assert_ne!(d, "allow", "{command:?} must not be Allow ({why})");
}

#[test]
fn comment_with_apostrophe_no_closing_quote_then_git_apply_is_not_allow() {
    assert_not_allow("comment", "# don't\ngit apply < patch");
}

#[test]
fn ansi_c_escaped_quote_then_git_apply_is_not_allow() {
    assert_not_allow("ansic", "echo $'a\\'b'\ngit apply < patch");
}

#[test]
fn quote_inside_command_substitution_then_git_apply_is_not_allow() {
    assert_not_allow("subst", "echo \"$(echo \"'\")\"\ngit apply < patch");
}

#[test]
fn sq_escaped_quote_stays_not_allow() {
    assert_not_allow("sq_escaped_quote", "'a\\'\ngit apply < patch");
}

/// A multi-line `git commit -m "..."` whose message has the line
/// `git apply < patch` and no expansion is text: Allow.
#[test]
fn msg_mention_multiline_commit_message_is_allow() {
    let cmd = "git commit -m \"fix the reader\n\ngit apply < patch\n\nthen done\"";
    let (d, why) = decision("msg_mention", cmd);
    assert_eq!(d, "allow", "{cmd:?} must be Allow ({why})");
}

/// With an expansion in the message the line is not skipped: the body of the
/// `$( )` is judged on its own and the reader line stays refused.
#[test]
fn msg_mention_with_command_substitution_is_not_allow() {
    assert_not_allow(
        "msg_subst",
        "git commit -m \"fix $(echo x)\n\ngit apply < patch\n\nthen done\"",
    );
}
