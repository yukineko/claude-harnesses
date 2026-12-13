// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T1d: in real current Claude Code transcripts every human-typed prompt
//! carries `origin: {"kind": "human"}` (promptSource "typed", "queued" or
//! absent). An explicit typed stop must therefore be recognized, while
//! injected / command-output lines (task-notification origin, `<bash-stdout>`,
//! `<local-command-stdout>` ...) must not count as a stop (CLAUDE.md section 3).
//! Shapes follow real transcripts (field names only; text is synthetic).
//! Independent test author.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

/// Run `fde stop-gate` with `payload` on stdin against `state`.
fn stop_gate(state: &Path, payload: &Value) -> Output {
    let elsewhere = TempPlace::new("fde-stopgate-human-cwd-");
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

fn gate_on(lines: &[String]) -> Output {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-human-");
    let t = write_transcript(&tdir, lines);
    stop_gate(&e.state.path, &payload(&t))
}

/// Real current human prompt: `origin: {kind: "human"}`, given promptSource
/// (None = field absent), given message content.
fn human_line(prompt_source: Option<&str>, content: Value) -> String {
    let mut v = json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "permissionMode": "default",
        "turnOrigin": "human",
        "origin": { "kind": "human" },
        "message": { "role": "user", "content": content }
    });
    if let Some(ps) = prompt_source {
        v["promptSource"] = json!(ps);
    }
    v.to_string()
}

/// Task-notification line: `origin` object of another kind, string content.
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

/// Real bash-mode / local-command lines as measured in transcripts: `origin`
/// is null (absent), no promptSource, no isMeta; stdout lines often carry
/// turnOrigin "human". `with_human_origin` additionally adds origin human.
fn command_output_line(content: &str, with_human_origin: bool) -> String {
    let mut v = json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "turnOrigin": "human",
        "message": { "role": "user", "content": content }
    });
    if with_human_origin {
        v["origin"] = json!({ "kind": "human" });
    }
    v.to_string()
}

#[test]
fn real_typed_prompt_with_human_origin_is_a_stop() {
    let out = gate_on(&[human_line(Some("typed"), json!("止めて"))]);
    let _ = assert_no_block(&out);
}

#[test]
fn real_queued_prompt_with_human_origin_is_a_stop() {
    let out = gate_on(&[human_line(Some("queued"), json!("止めて"))]);
    let _ = assert_no_block(&out);
}

#[test]
fn real_human_prompt_without_prompt_source_is_a_stop() {
    let out = gate_on(&[human_line(None, json!("止めて"))]);
    let _ = assert_no_block(&out);
}

#[test]
fn human_origin_array_content_is_a_stop() {
    let out = gate_on(&[human_line(
        Some("typed"),
        json!([{ "type": "text", "text": "止めて" }]),
    )]);
    let _ = assert_no_block(&out);
}

#[test]
fn control_task_notification_with_stop_word_does_not_allow() {
    let out = gate_on(&[
        human_line(Some("typed"), json!("やって")),
        assistant_line("ok"),
        task_notification_line("a job asked to 止める the loop"),
    ]);
    let _ = assert_block(&out);
}

#[test]
fn bash_stdout_real_shape_is_not_a_stop() {
    let out = gate_on(&[command_output_line(
        "<bash-stdout>please 止める now</bash-stdout><bash-stderr></bash-stderr>",
        false,
    )]);
    let _ = assert_block(&out);
}

#[test]
fn bash_stdout_with_human_origin_is_not_a_stop() {
    let out = gate_on(&[command_output_line(
        "<bash-stdout>please 止める now</bash-stdout><bash-stderr></bash-stderr>",
        true,
    )]);
    let _ = assert_block(&out);
}

#[test]
fn bash_input_is_not_a_stop() {
    let out = gate_on(&[command_output_line(
        "<bash-input>echo 止める</bash-input>",
        false,
    )]);
    let _ = assert_block(&out);
}

#[test]
fn local_command_stdout_real_shape_is_not_a_stop() {
    let out = gate_on(&[command_output_line(
        "<local-command-stdout>please 止める now</local-command-stdout>",
        false,
    )]);
    let _ = assert_block(&out);
}

#[test]
fn local_command_stdout_with_human_origin_is_not_a_stop() {
    let out = gate_on(&[command_output_line(
        "<local-command-stdout>please 止める now</local-command-stdout>",
        true,
    )]);
    let _ = assert_block(&out);
}
