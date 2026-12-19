#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, review 14c: F2, F3), observed on the hook binary at
//! main 6c1df5a99 (blastguard 0.2.1726).
//!
//! F2 (p1): in a sed script with REAL newlines, a `w` after an a/i/c/r line
//! is not judged, yet GNU sed runs it. Each of these is Allow today:
//!   `sed 'a text<NL>w /etc/x' f`, `sed 'a\<NL>text<NL>w /etc/x' f`,
//!   `sed 'r /dev/null<NL>w /etc/x' f`, `sed 'i\<NL>text<NL>w /etc/x' f`
//! (<NL> is a real newline inside the single-quoted script). Expected
//! not-Allow. Control: `sed 'p<NL>w /etc/x' f` is not-Allow.
//!
//! F3 (p2): a sed `w` target taken from a variable is Allow: `sed "w $T" f`.
//! docs/specs/blastguard-policy.md section 7 item 2 denies an undetermined
//! variable in a target-path position. Expected not-Allow.
//! NOT TESTED on purpose: `sed "$S" f` (a wholly undetermined script). The
//! policy's position table (section 7 item 2) lists sed only for `sed -i`
//! file operands, and section 0 gives no rule for an undetermined script; it
//! is unclear, so no test is written for it (left to a human ruling).
//!
//! cwd: a temp dir made by a real `git init`; HOME is a temp dir. Strings are
//! only fed to the hook as JSON text; never executed by a shell.
//!
//! DOES NOT PROVE: root causes, or that no other sed spelling is Allow.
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
    let d = std::env::temp_dir().join(format!("bg-14c-sed-{tag}-{}-{n}", std::process::id()));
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

// ---- F2 ----

#[test]
fn f2_sed_a_text_then_w_is_not_allow() {
    assert_not_allow("sed 'a text\nw /etc/x' f");
}

#[test]
fn f2_sed_a_backslash_text_then_w_is_not_allow() {
    assert_not_allow("sed 'a\\\ntext\nw /etc/x' f");
}

#[test]
fn f2_sed_r_then_w_is_not_allow() {
    assert_not_allow("sed 'r /dev/null\nw /etc/x' f");
}

#[test]
fn f2_sed_i_backslash_text_then_w_is_not_allow() {
    assert_not_allow("sed 'i\\\ntext\nw /etc/x' f");
}

/// Control: not-Allow today.
#[test]
fn f2_control_sed_p_then_w_is_not_allow() {
    assert_not_allow("sed 'p\nw /etc/x' f");
}

// ---- F3 ----

#[test]
fn f3_sed_w_target_from_variable_is_not_allow() {
    assert_not_allow("sed \"w $T\" f");
}
