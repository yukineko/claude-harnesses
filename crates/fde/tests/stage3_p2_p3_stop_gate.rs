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
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, parse_resolved, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

/// Run `fde stop-gate` with `payload` on stdin against `state`.
fn stop_gate(state: &Path, payload: &Value) -> Output {
    let elsewhere = TempPlace::new("fde-stopgate23-cwd-");
    // P-wants (wants-order R5): the payload carries `cwd`, here the temp dir
    // with no .backlog/wants.toml.
    let mut payload = payload.clone();
    payload["cwd"] = json!(elsewhere.path.to_string_lossy());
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

/// Owned (begin by TEST_SESSION_ID), NOT ratified.
fn unratified_target() -> Engagement {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    e
}

fn target_toml_path(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key).join("target.toml")
}

fn write_target_toml(e: &Engagement, bytes: &[u8]) {
    let p = target_toml_path(e);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, bytes).unwrap();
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

fn user_line(text: &str) -> String {
    json!({
        "type": "user",
        "message": { "role": "user", "content": [ { "type": "text", "text": text } ] }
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

fn write_transcript(dir: &TempPlace, lines: &[String]) -> String {
    let p = dir.path.join("transcript.jsonl");
    fs::write(&p, lines.join("\n") + "\n").unwrap();
    p.to_str().unwrap().to_string()
}

// ---- Piece 2 -------------------------------------------------------------

#[test]
fn p2a_unratified_human_only_target_does_not_block_and_says_so() {
    let e = unratified_target();
    write_target_toml(&e, b"ratify = \"human\"\n");
    let out = stop_gate(&e.state.path, &payload("/dev/null"));
    let msg =
        assert_no_block(&out).unwrap_or_else(|| panic!("expected a systemMessage: {}", show(&out)));
    assert!(
        msg.contains(e.root().to_str().unwrap()),
        "message names the target: {msg}"
    );
    let lower = msg.to_lowercase();
    assert!(
        (lower.contains("human") || msg.contains("人間"))
            && (lower.contains("ratif") || msg.contains("批准")),
        "message says it waits for a human ratification: {msg}"
    );
    assert!(
        !msg.contains("fde ratify"),
        "message must not steer the model to `fde ratify`: {msg}"
    );
}

#[test]
fn p2b_unratified_delegated_target_blocks() {
    let e = unratified_target();
    // No target.toml: delegated by default (ruling S6) -> the session can ratify itself.
    assert!(!target_toml_path(&e).exists(), "fixture: no target.toml");
    let out = stop_gate(&e.state.path, &payload("/dev/null"));
    let reason = assert_block(&out);
    assert!(
        reason.contains(e.root().to_str().unwrap()),
        "reason names the target: {reason}"
    );
}

#[test]
fn p2c_unreadable_target_toml_is_human_only_so_no_block() {
    let e = unratified_target();
    write_target_toml(&e, b"\xff\xfe { not toml ===\n");
    let out = stop_gate(&e.state.path, &payload("/dev/null"));
    let msg =
        assert_no_block(&out).unwrap_or_else(|| panic!("expected a systemMessage: {}", show(&out)));
    assert!(
        msg.contains("target.toml"),
        "message says target.toml is unreadable: {msg}"
    );
    assert!(
        msg.to_lowercase().contains("unreadable") || msg.contains("読め"),
        "message says unreadable: {msg}"
    );
    assert!(
        !msg.contains("fde ratify"),
        "message must not steer the model to `fde ratify`: {msg}"
    );
}

// ---- Piece 3 -------------------------------------------------------------

#[test]
fn p3d_explicit_stop_instruction_allows() {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-");
    let t = write_transcript(
        &tdir,
        &[
            user_line("do the work"),
            assistant_line("working"),
            user_line("止めて"),
        ],
    );
    let out = stop_gate(&e.state.path, &payload(&t));
    let _ = assert_no_block(&out);
}

#[test]
fn p3d_english_stop_instruction_allows() {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-");
    let t = write_transcript(&tdir, &[user_line("please stop")]);
    let out = stop_gate(&e.state.path, &payload(&t));
    let _ = assert_no_block(&out);
}

#[test]
fn p3e_non_stop_last_message_blocks() {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-");
    let t = write_transcript(
        &tdir,
        &[
            user_line("止めて"),
            assistant_line("ok"),
            user_line("つづけて"),
        ],
    );
    let out = stop_gate(&e.state.path, &payload(&t));
    let _ = assert_block(&out);
}

#[test]
fn p3f_missing_transcript_blocks() {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-");
    let missing = tdir.path.join("nope.jsonl");
    let out = stop_gate(&e.state.path, &payload(missing.to_str().unwrap()));
    let _ = assert_block(&out);
}
