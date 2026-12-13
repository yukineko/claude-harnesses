// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Injected user-role transcript lines that are NOT marked `isMeta` (task
//! notifications, compact summaries, api-request-blob lines) must never count
//! as a user stop signal (CLAUDE.md section 3). Shapes follow real Claude Code
//! transcripts (field names only; text is synthetic). Independent test author.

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

/// A realistic typed prompt: string content, promptSource "typed",
/// turnOrigin "human", no `isMeta`, no `origin`.
fn typed_line(text: &str) -> String {
    json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "permissionMode": "default",
        "promptSource": "typed",
        "turnOrigin": "human",
        "message": { "role": "user", "content": text }
    })
    .to_string()
}

/// Task-notification line: `origin` object, string content, no `isMeta`.
fn task_notification_line(body: &str) -> String {
    json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "promptSource": "system",
        "turnOrigin": "task_notification",
        "origin": { "kind": "task-notification", "producer": "session-task" },
        "message": {
            "role": "user",
            "content": format!("<task-notification>\n<summary>{body}</summary>\n</task-notification>")
        }
    })
    .to_string()
}

/// Compact summary line: `isCompactSummary: true`, no `isMeta`.
fn compact_summary_line(body: &str) -> String {
    json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "isCompactSummary": true,
        "isVisibleInTranscriptOnly": true,
        "message": {
            "role": "user",
            "content": format!("This session is being continued from a previous conversation that ran out of context.\n\nSummary:\n{body}")
        }
    })
    .to_string()
}

/// api-request-blob line: top-level type "api-request-blob", `hash`, message
/// role "user" with an array of text blocks, no `isMeta`.
fn api_request_blob_line(body: &str) -> String {
    json!({
        "type": "api-request-blob",
        "hash": "0123456789abcdef",
        "message": {
            "role": "user",
            "content": [
                { "type": "text", "text": "SYSTEM NOTIFICATION" },
                { "type": "text", "text": body }
            ]
        }
    })
    .to_string()
}

#[test]
fn task_notification_stop_word_does_not_allow() {
    let out = gate_on(&[
        typed_line("やって"),
        assistant_line("ok"),
        task_notification_line("background job: 止めて ください と出力された"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn compact_summary_stop_word_does_not_allow() {
    let out = gate_on(&[
        typed_line("やって"),
        assistant_line("ok"),
        compact_summary_line("the user earlier asked to 止める the loop"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn api_request_blob_stop_word_does_not_allow() {
    let out = gate_on(&[
        typed_line("やって"),
        assistant_line("ok"),
        api_request_blob_line("止めて"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn control_realistic_typed_stop_allows() {
    let out = gate_on(&[typed_line("止めて")]);
    let _ = assert_no_block(&out);
}

#[test]
fn control_task_notification_after_typed_stop_does_not_cancel_it() {
    let out = gate_on(&[
        typed_line("止めて"),
        assistant_line("ok"),
        task_notification_line("background job finished"),
    ]);
    let _ = assert_no_block(&out);
}

#[test]
fn typed_matomete_is_not_a_stop() {
    let out = gate_on(&[typed_line("結果をまとめて")]);
    let _ = assert_block(&out);
}
