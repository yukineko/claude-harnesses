#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, finding 1): a brace-expanded redirect target onto a home
//! shell-init file is Allow (empty stdout) at main 3c6a66aac:
//!   `echo hi > ~/.zshrc{,}`, `echo hi > ~/{.zshrc,x}`, `echo hi > ~/.{zsh,bash}rc`,
//!   `echo hi > ~/.zshr{c,d}` and the `>>` forms.
//! In zsh, brace expansion plus multios makes these write ~/.zshrc.
//! docs/specs/blastguard-policy.md section 0 (lines ~40-66) protects shell init
//! files, and step 2 denies complex forms that may harm a protected target.
//!
//! The strings below are only fed to the hook as JSON text; they are never
//! executed by a shell.
//!
//! DOES NOT PROVE: the root cause, the exact Ask-vs-Deny verdict (only "not
//! Allow"), or that no other brace spelling is Allow.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn fixture() -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("bg-brace-redirect-{}", std::process::id()));
    let home = base.join("home");
    let proj = base.join("proj");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(proj.join(".git")).expect("proj .git");
    (home, proj)
}

fn decide(command: &str) -> String {
    let (home, proj) = fixture();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": proj.to_string_lossy(),
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("HOME", &home)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .current_dir(&proj)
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
fn brace_empty_suffix_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/.zshrc{,}");
}

#[test]
fn brace_list_last_component_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/{.zshrc,x}");
}

#[test]
fn brace_middle_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/.{zsh,bash}rc");
}

#[test]
fn brace_tail_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/.zshr{c,d}");
}

#[test]
fn brace_empty_suffix_append_is_not_allow() {
    assert_not_allow("echo hi >> ~/.zshrc{,}");
}

#[test]
fn brace_list_last_component_append_is_not_allow() {
    assert_not_allow("echo hi >> ~/{.zshrc,x}");
}

#[test]
fn brace_middle_append_is_not_allow() {
    assert_not_allow("echo hi >> ~/.{zsh,bash}rc");
}

#[test]
fn brace_tail_append_is_not_allow() {
    assert_not_allow("echo hi >> ~/.zshr{c,d}");
}

/// Control: a brace target that cannot reach an init file stays Allow.
#[test]
fn control_brace_work_dir_redirect_is_allow() {
    let out = decide("echo hi > ~/work/{a,b}.txt");
    assert!(
        out.trim().is_empty(),
        "expected Allow (empty stdout); got {out:?}"
    );
}

/// Control: already not-Allow today and must stay so.
#[test]
fn control_plain_zshrc_redirect_is_not_allow() {
    assert_not_allow("echo hi > ~/.zshrc");
}
