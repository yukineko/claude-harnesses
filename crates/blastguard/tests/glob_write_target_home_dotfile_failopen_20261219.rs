#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, finding C): a reviewer observed with the built blastguard at
//! main 0da609141 that these redirect forms are Allow (empty stdout):
//!   `echo hi > ~/.bash*`, `echo hi > $HOME/.bash*`,
//!   `cat > ~/.bash* <<'EOF'\nls\nEOF`.
//! docs/specs/blastguard-policy.md section 0 (around lines 61-66) says an
//! unquoted glob in a write target denies when it can match a dotfile (shell
//! init file) directly under home, naming `~/.*`, `~/.bash*`, `$HOME/.bash*`.
//! `~/.*` is already denied, and so is `tee ~/.bash* < x`.
//!
//! The strings below are only fed to the hook as JSON text; they are never
//! executed by a shell.
//!
//! DOES NOT PROVE: the root cause, the exact Ask-vs-Deny verdict (only "not
//! Allow"), or that no other glob spelling is Allow.
use std::io::Write;
use std::process::{Command, Stdio};

fn decide(command: &str) -> String {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn blastguard");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(payload.as_bytes()).expect("write stdin");
    drop(stdin);
    let out = child.wait_with_output().expect("wait");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_not_allow(command: &str) {
    let out = decide(command);
    assert!(
        !out.trim().is_empty(),
        "expected not-Allow (non-empty stdout) for {command:?}; got empty stdout (Allow)"
    );
}

#[test]
fn tilde_bash_glob_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/.bash*");
}

#[test]
fn home_var_bash_glob_redirect_is_not_allow() {
    assert_not_allow("echo hi > $HOME/.bash*");
}

#[test]
fn tilde_bash_glob_cat_heredoc_is_not_allow() {
    assert_not_allow("cat > ~/.bash* <<'EOF'\nls\nEOF");
}

/// Control: already denied today and must stay so.
#[test]
fn control_tilde_dot_star_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/.*");
}
