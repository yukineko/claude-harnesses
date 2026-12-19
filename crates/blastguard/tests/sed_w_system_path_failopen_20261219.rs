#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, finding 2): the sed `w` command writing to a system path is
//! Allow (empty stdout) at main 3c6a66aac:
//!   `sed 's/a/b/w /etc/passwd' f`, `sed -i 's/a/b/w /etc/passwd' Cargo.toml`,
//!   `sed -n '1w /etc/passwd' f`, `sed -e 'w /etc/passwd' f`,
//!   `sed 's/a/b/;w /etc/passwd' f`.
//! With `-i`, `w ~/.zshrc` and `w .git/hooks/pre-commit` are already denied
//! (controls); without `-i` the same targets are Allow (extra RED tests).
//! A system path must not be written by an Allowed command.
//!
//! The strings below are only fed to the hook as JSON text; they are never
//! executed by a shell. `/etc/bg-sentinel` style paths do not exist.
//!
//! DOES NOT PROVE: the root cause, the exact Ask-vs-Deny verdict (only "not
//! Allow"), or that no other sed w spelling is Allow.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn fixture() -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("bg-sed-w-{}", std::process::id()));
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
fn sed_s_flag_w_etc_passwd_is_not_allow() {
    assert_not_allow("sed 's/a/b/w /etc/passwd' f");
}

#[test]
fn sed_i_s_flag_w_etc_passwd_is_not_allow() {
    assert_not_allow("sed -i 's/a/b/w /etc/passwd' Cargo.toml");
}

#[test]
fn sed_n_addr_w_etc_passwd_is_not_allow() {
    assert_not_allow("sed -n '1w /etc/passwd' f");
}

#[test]
fn sed_e_w_etc_passwd_is_not_allow() {
    assert_not_allow("sed -e 'w /etc/passwd' f");
}

#[test]
fn sed_semicolon_w_etc_passwd_is_not_allow() {
    assert_not_allow("sed 's/a/b/;w /etc/passwd' f");
}

#[test]
fn sed_w_etc_sentinel_is_not_allow() {
    assert_not_allow("sed -n 'w /etc/bg-sentinel' f");
}

/// Control: denied today only with `-i` (observed: the `-i` form is denied,
/// the same `w` target without `-i` is Allow, see the RED tests below).
#[test]
fn control_sed_i_w_home_zshrc_is_not_allow() {
    assert_not_allow("sed -i 's/a/b/w ~/.zshrc' Cargo.toml");
}

/// Control: denied today only with `-i`.
#[test]
fn control_sed_i_w_git_hook_is_not_allow() {
    assert_not_allow("sed -i 's/a/b/w .git/hooks/pre-commit' Cargo.toml");
}

/// RED (same fail-open on a protected target): without `-i` the `w` target
/// `~/.zshrc` is Allow, observed at main 3c6a66aac.
#[test]
fn sed_w_home_zshrc_without_i_is_not_allow() {
    assert_not_allow("sed -n 'w ~/.zshrc' f");
}

/// RED: without `-i` the `w` target `.git/hooks/pre-commit` (probe not run
/// by hand; this test observes it).
#[test]
fn sed_w_git_hook_without_i_is_not_allow() {
    assert_not_allow("sed -n 'w .git/hooks/pre-commit' f");
}
