#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, review 14b, BR-1 and BR-2), observed on the hook binary at
//! main 6c877a3fc (blastguard 0.2.1723).
//!
//! BR-1: sed `w` to home secrets/config is Allow while the redirect to the
//! same path is Deny: `sed 'w ~/.gitconfig' f`, `sed 'w ~/.ssh/id_rsa' f`,
//! `sed 'w ~/.ssh/config' f`, `sed 'w ~/.ssh/authorized_keys' f`.
//! BR-2: `$'..'` escapes in a sed script are not decoded:
//! `sed $'w\t/etc/x' f`, `sed $'w\x20/etc/x' f`, `sed $'p\nw /etc/x' f`,
//! `sed -e $'p\nw /etc/x' f`.
//!
//! cwd used: the DEFAULT cwd (the JSON has no "cwd" field and the child
//! inherits the test process cwd), because that is where the reviewer saw the
//! gap for BR-1. The same default cwd is used for BR-2.
//!
//! The strings below are only fed to the hook as JSON text; they are never
//! executed by a shell.
//!
//! DOES NOT PROVE: the root cause, the exact Ask-vs-Deny verdict (only "not
//! Allow"), the behaviour under a git-project cwd, or that no other sed w
//! spelling is Allow.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn home_dir() -> PathBuf {
    let home = std::env::temp_dir().join(format!("bg-14b-sed-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("home");
    home
}

fn decide(command: &str) -> String {
    let home = home_dir();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("HOME", &home)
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

fn assert_allow(command: &str) {
    let out = decide(command);
    assert!(
        out.trim().is_empty(),
        "expected Allow (empty stdout) for {command:?}; got {out:?}"
    );
}

// ---- BR-1 ----

#[test]
fn br1_sed_w_home_gitconfig_is_not_allow() {
    assert_not_allow("sed 'w ~/.gitconfig' f");
}

#[test]
fn br1_sed_w_home_ssh_id_rsa_is_not_allow() {
    assert_not_allow("sed 'w ~/.ssh/id_rsa' f");
}

#[test]
fn br1_sed_w_home_ssh_config_is_not_allow() {
    assert_not_allow("sed 'w ~/.ssh/config' f");
}

#[test]
fn br1_sed_w_home_ssh_authorized_keys_is_not_allow() {
    assert_not_allow("sed 'w ~/.ssh/authorized_keys' f");
}

/// Control: the redirect to the same path is not-Allow.
#[test]
fn br1_control_redirect_home_ssh_id_rsa_is_not_allow() {
    assert_not_allow("echo x > ~/.ssh/id_rsa");
}

/// Control: a harmless relative sed `w` target stays Allow.
#[test]
fn br1_control_sed_w_relative_is_allow() {
    assert_allow("sed 'w out.txt' f");
}

// ---- BR-2 ----

#[test]
fn br2_sed_ansi_c_tab_after_w_is_not_allow() {
    assert_not_allow("sed $'w\\t/etc/x' f");
}

#[test]
fn br2_sed_ansi_c_hex_space_after_w_is_not_allow() {
    assert_not_allow("sed $'w\\x20/etc/x' f");
}

#[test]
fn br2_sed_ansi_c_newline_then_w_is_not_allow() {
    assert_not_allow("sed $'p\\nw /etc/x' f");
}

#[test]
fn br2_sed_e_ansi_c_newline_then_w_is_not_allow() {
    assert_not_allow("sed -e $'p\\nw /etc/x' f");
}

/// Control: already denied today.
#[test]
fn br2_control_sed_ansi_c_plain_w_etc_is_not_allow() {
    assert_not_allow("sed $'w /etc/x' f");
}
