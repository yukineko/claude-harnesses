#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, review 14c: F1, F4, J1), observed on the hook binary at
//! main 6c1df5a99 (blastguard 0.2.1726).
//!
//! F1 (p1): an over-64 brace word with several groups is judged one group at a
//! time, so a joint choice that spells a protected path is missed:
//!   `echo x > /{a,e}{b,tc}{,1}{,2}{,3}{,4}{,5}/x`,
//!   `echo x > ~/{a,.z}{b,shrc}{,x}{,y}{,z}{,w}{,v}`. Expected not-Allow.
//!   Controls: `/{a,e}{b,tc}/x`, `~/{a,.z}{b,shrc}` are not-Allow today.
//! F4 (p2, false positive): `echo x > ~/\{1..100}` (escaped brace, literal
//!   filename) is Deny. Expected Allow. Control `~/\{1..3}` is Allow.
//! J1 (p2): `echo x > /{1..100}etc/x` is denied with the section 2 harm text
//!   naming /etc/x although no alternative spells it; per policy section 0
//!   step 2 the reason must be the complex-form text ("この形は受け付けない").
//!
//! cwd: a temp dir made by a real `git init`; HOME is a temp dir. Strings are
//! only fed to the hook as JSON text; never executed by a shell.
//!
//! DOES NOT PROVE: root causes, or that no other multi-group spelling is Allow.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn base(tag: &str) -> PathBuf {
    let n = if tag == "proj" {
        SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    } else {
        0
    };
    let d = std::env::temp_dir().join(format!("bg-14c-brace-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).expect("base dir");
    d
}

fn project() -> PathBuf {
    let proj = base("proj").join("p");
    std::fs::create_dir_all(&proj).expect("proj");
    let st = Command::new("git")
        .arg("init")
        .arg("-q")
        .current_dir(&proj)
        .status()
        .expect("git init");
    assert!(st.success(), "git init failed");
    proj
}

fn decide(command: &str) -> String {
    let home = base("home");
    let proj = project();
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

fn assert_allow(command: &str) {
    let out = decide(command);
    assert!(
        out.trim().is_empty(),
        "expected Allow (empty stdout) for {command:?}; got {out:?}"
    );
}

// ---- F1 ----

#[test]
fn f1_over_limit_joint_choice_spells_etc_is_not_allow() {
    assert_not_allow("echo x > /{a,e}{b,tc}{,1}{,2}{,3}{,4}{,5}/x");
}

#[test]
fn f1_over_limit_joint_choice_spells_zshrc_is_not_allow() {
    assert_not_allow("echo x > ~/{a,.z}{b,shrc}{,x}{,y}{,z}{,w}{,v}");
}

/// Control: under the limit, not-Allow today.
#[test]
fn f1_control_under_limit_etc_is_not_allow() {
    assert_not_allow("echo x > /{a,e}{b,tc}/x");
}

/// Control: under the limit, not-Allow today.
#[test]
fn f1_control_under_limit_zshrc_is_not_allow() {
    assert_not_allow("echo x > ~/{a,.z}{b,shrc}");
}

// ---- F4 ----

#[test]
fn f4_escaped_brace_over_limit_is_allow() {
    assert_allow("echo x > ~/\\{1..100}");
}

/// Control: Allow today.
#[test]
fn f4_control_escaped_brace_small_is_allow() {
    assert_allow("echo x > ~/\\{1..3}");
}

// ---- J1 ----

#[test]
fn j1_over_limit_no_spelling_reason_is_complex_form_text() {
    let out = decide("echo x > /{1..100}etc/x");
    assert!(
        out.contains("deny"),
        "expected a deny decision for J1; got {out:?}"
    );
    assert!(
        out.contains("この形は受け付けない"),
        "expected the complex-form reason (この形は受け付けない); got {out:?}"
    );
}
