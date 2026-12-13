// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 pieces 2 and 3 (docs/DESIGN-fde-stage3-flow-integration.md, D-2):
//! the `fde stop-gate` Stop hook lets a stop through in two more cases.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//!
//! Piece 2: an owned target that is not ratified AND whose state-dir
//! `target.toml` says `ratify = "human"` is waiting for a human. Blocking
//! would deadlock (the session may not ratify it) or invite bypassing the
//! ratification gate, so the hook allows with a `systemMessage` that names the
//! target and says it waits for a human ratification. The message must not
//! contain `fde ratify` (the model must not be steered to run it). Delegated
//! ratify (no target.toml) is something the session can do itself -> block.
//! Recorded AI decision: an unreadable target.toml is treated by fde as
//! human-only, so the session cannot ratify it either; it gets the same
//! allow-with-systemMessage (naming the unreadable target.toml), not a block.
//!
//! Piece 3: if the last user message in the Stop payload's `transcript_path`
//! is an explicit stop instruction (autoflow's `stop_intent` semantics), the
//! hook allows (a systemMessage is fine). Otherwise, or if the transcript is
//! missing, behaviour is piece 1 (block): no stop intent is assumed.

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

/// A tool_result user line (list content), as arrives after the human typed.
fn tool_result_line(id: &str) -> String {
    json!({
        "type": "user",
        "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": id, "content": "ok" }
        ] }
    })
    .to_string()
}

/// The duplicated `api-request-blob` line carrying the same message.
fn blob_of(line: &str) -> String {
    let v: Value = serde_json::from_str(line).unwrap();
    json!({ "type": "api-request-blob", "message": v["message"] }).to_string()
}

fn gate_on(lines: &[String]) -> Output {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-");
    let t = write_transcript(&tdir, lines);
    stop_gate(&e.state.path, &payload(&t))
}

#[test]
fn fix1_string_content_stop_phrase_allows() {
    let out = gate_on(&[user_string_line("止めて")]);
    let _ = assert_no_block(&out);
}

#[test]
fn fix1_string_content_english_stop_allows() {
    let out = gate_on(&[user_string_line("please stop")]);
    let _ = assert_no_block(&out);
}

#[test]
fn fix1_string_content_non_stop_blocks() {
    let out = gate_on(&[user_string_line("やって")]);
    let _ = assert_block(&out);
}

#[test]
fn fix1_string_stop_followed_by_tool_results_still_allows() {
    let out = gate_on(&[
        user_string_line("止めて"),
        assistant_line("ok"),
        tool_result_line("toolu_x"),
        tool_result_line("toolu_y"),
    ]);
    let _ = assert_no_block(&out);
}

#[test]
fn fix1_string_stop_walked_back_by_later_string_message_blocks() {
    let out = gate_on(&[
        user_string_line("止めて"),
        assistant_line("ok"),
        user_string_line("つづけて"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn fix1_duplicated_api_request_blob_does_not_change_stop() {
    let l = user_string_line("止めて");
    let out = gate_on(&[l.clone(), blob_of(&l)]);
    let _ = assert_no_block(&out);
}

#[test]
fn fix1_duplicated_api_request_blob_does_not_change_non_stop() {
    let l = user_string_line("やって");
    let out = gate_on(&[l.clone(), blob_of(&l)]);
    let _ = assert_block(&out);
}
