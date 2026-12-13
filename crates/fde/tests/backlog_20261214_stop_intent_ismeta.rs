// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! isMeta lines (injected by Claude Code, not typed by the user) must never
//! count as a user stop signal (CLAUDE.md section 3). Independent test author.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

/// Run `fde stop-gate` with `payload` on stdin against `state`.
fn stop_gate(state: &Path, payload: &Value) -> Output {
    let elsewhere = TempPlace::new("fde-stopgate23-cwd-");
    let mut c = Command::new(fde_bin());
    c.current_dir(&elsewhere.path)
        .arg("stop-gate")
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde stop-gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(payload.to_string().as_bytes());
    }
    child.wait_with_output().expect("wait fde stop-gate")
}

fn payload(transcript: &str) -> Value {
    json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": false,
        "transcript_path": transcript,
        "hook_event_name": "Stop",
    })
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", show(out)))
}

fn assert_block(out: &Output) -> String {
    assert_eq!(code(out), Some(0), "stop-gate must exit 0: {}", show(out));
    let v = json_of(out);
    assert_eq!(v["decision"], "block", "decision: {}", show(out));
    v["reason"].as_str().expect("reason string").to_string()
}

/// Asserts exit 0, no block decision, and returns the systemMessage (if any).
fn assert_no_block(out: &Output) -> Option<String> {
    assert_eq!(code(out), Some(0), "stop-gate must exit 0: {}", show(out));
    let s = stdout(out);
    if s.trim().is_empty() {
        return None;
    }
    let v = json_of(out);
    assert_ne!(v["decision"], "block", "must not block: {}", show(out));
    v["systemMessage"].as_str().map(str::to_string)
}

/// Ratified target, R1 RED (so report says 1: incomplete).
fn red_target() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&out), Some(0), "RED R1: {}", show(&out));
    e
}

fn assistant_line(text: &str) -> String {
    json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [ { "type": "text", "text": text } ] }
    })
    .to_string()
}

fn write_transcript(dir: &TempPlace, lines: &[String]) -> String {
    let p = dir.path.join("transcript.jsonl");
    fs::write(&p, lines.join("\n") + "\n").unwrap();
    p.to_str().unwrap().to_string()
}

// ---- Piece 2 -------------------------------------------------------------

/// A message the human typed in real Claude Code transcripts: `content` is a
/// plain STRING, not a block list.
fn user_string_line(text: &str) -> String {
    json!({
        "type": "user",
        "message": { "role": "user", "content": text }
    })
    .to_string()
}

fn gate_on(lines: &[String]) -> Output {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-");
    let t = write_transcript(&tdir, lines);
    stop_gate(&e.state.path, &payload(&t))
}

fn meta_string_line(text: &str) -> String {
    json!({
        "type": "user",
        "isMeta": true,
        "message": { "role": "user", "content": text }
    })
    .to_string()
}

fn meta_array_line(text: &str) -> String {
    json!({
        "type": "user",
        "isMeta": true,
        "message": { "role": "user", "content": [ { "type": "text", "text": text } ] }
    })
    .to_string()
}

#[test]
fn ismeta_string_stop_word_does_not_allow() {
    let out = gate_on(&[
        user_string_line("やって"),
        assistant_line("ok"),
        meta_string_line("Stop hook feedback:\naskroute: gate が止めるかどうかは確かめていません"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn ismeta_array_stop_word_does_not_allow() {
    let out = gate_on(&[
        user_string_line("やって"),
        assistant_line("ok"),
        meta_array_line("Another Claude session sent a message: 止めて"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn control_real_typed_stop_still_allows() {
    let out = gate_on(&[user_string_line("止めて")]);
    let _ = assert_no_block(&out);
}

#[test]
fn control_ismeta_after_real_stop_does_not_cancel_it() {
    let out = gate_on(&[
        user_string_line("止めて"),
        assistant_line("ok"),
        meta_string_line("Stop hook feedback:\nplease continue the work"),
    ]);
    let _ = assert_no_block(&out);
}
