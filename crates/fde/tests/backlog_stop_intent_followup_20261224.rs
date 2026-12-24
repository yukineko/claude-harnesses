// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24, pending p-8db278ee): the user typed 「きりのいいところで
//! 止めて」, then, five stops' worth of work later at most, 「不要なworktreeは
//! けして」. The first stop-gate run recognized the stop; after the second
//! message `stop_intent::last_user_signal` had replaced it with that message,
//! and `fde stop-gate` blocked again. The phrase alone IS recognized (control).
//!
//! Spec note: whether a follow-up chore keeps the stop in force is not yet
//! ruled by the user; this test states the expectation of the backlog row.
//! It does not say which later messages (「続けて」 etc.) cancel a stop.

mod common;

use std::fs;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

fn human_line(text: &str) -> String {
    json!({
        "type": "user",
        "origin": { "kind": "human" },
        "promptSource": "typed",
        "message": { "role": "user", "content": text }
    })
    .to_string()
}

fn assistant_line(text: &str) -> String {
    json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [ { "type": "text", "text": text } ] }
    })
    .to_string()
}

/// `fde stop-gate` over `lines`, with a ratified target whose R1 is only RED.
fn gate_on(lines: &[String]) -> Output {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));

    let tdir = TempPlace::new("fde-transcript-followup-");
    let transcript = tdir.path.join("transcript.jsonl");
    fs::write(&transcript, lines.join("\n") + "\n").unwrap();
    let cwd = TempPlace::new("fde-stopgate-followup-cwd-");
    let mut child = Command::new(fde_bin())
        .current_dir(&cwd.path)
        .arg("stop-gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde stop-gate");
    let payload = json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": false,
        "transcript_path": transcript.to_str().unwrap(),
        "hook_event_name": "Stop",
    });
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write payload");
    child.wait_with_output().expect("wait fde stop-gate")
}

fn blocked(out: &Output) -> bool {
    assert_eq!(code(out), Some(0), "stop-gate must exit 0: {}", show(out));
    let s = stdout(out);
    if s.trim().is_empty() {
        return false;
    }
    let v: Value = serde_json::from_str(s.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", show(out)));
    v["decision"] == "block"
}

#[test]
fn control_the_phrase_alone_is_a_stop() {
    let out = gate_on(&[human_line("きりのいいところで止めて")]);
    assert!(!blocked(&out), "{}", show(&out));
}

/// Control: without any stop instruction the same target blocks.
#[test]
fn control_a_chore_alone_is_not_a_stop() {
    let out = gate_on(&[human_line("不要なworktreeはけして")]);
    assert!(blocked(&out), "{}", show(&out));
}

#[test]
#[ignore = "backlog RED(065b353f): a later chore message cancels the user's explicit stop instruction"]
fn stop_instruction_survives_a_followup_chore() {
    let out = gate_on(&[
        human_line("きりのいいところで止めて"),
        assistant_line("区切りのよいところで止めます"),
        human_line("不要なworktreeはけして"),
        assistant_line("削除しました"),
    ]);
    assert!(!blocked(&out), "stop must stay in force: {}", show(&out));
}
