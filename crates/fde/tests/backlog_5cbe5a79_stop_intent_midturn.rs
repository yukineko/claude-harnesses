// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 5cbe5a79: an explicit stop the user sent must be recognized when it
//! is recorded (a) as a mid-turn `queued_command` attachment, or (b) as an
//! `AskUserQuestion` answer wrapped in `"<question>"="<answer>"` prose with the
//! chosen value in `toolUseResult.answers`. Only what the human chose/typed
//! counts: not other origins, and not the question text (CLAUDE.md section 3).
//! Shapes follow real transcripts (field names only; text is synthetic).
//! Independent test author.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

const MIDTURN_STOP: &str = "今の作業をやってmerge,pushしたら止めて";

/// Run `fde stop-gate` with `payload` on stdin against `state`.
fn stop_gate(state: &Path, payload: &Value) -> Output {
    let elsewhere = TempPlace::new("fde-stopgate-midturn-cwd-");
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

fn assert_block(out: &Output) {
    assert_eq!(code(out), Some(0), "stop-gate must exit 0: {}", show(out));
    let v = json_of(out);
    assert_eq!(v["decision"], "block", "decision: {}", show(out));
}

fn assert_no_block(out: &Output) {
    assert_eq!(code(out), Some(0), "stop-gate must exit 0: {}", show(out));
    if stdout(out).trim().is_empty() {
        return;
    }
    let v = json_of(out);
    assert_ne!(v["decision"], "block", "must not block: {}", show(out));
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

fn gate_on(lines: &[String]) -> Output {
    let e = red_target();
    let tdir = TempPlace::new("fde-transcript-midturn-");
    let p = tdir.path.join("transcript.jsonl");
    fs::write(&p, lines.join("\n") + "\n").unwrap();
    stop_gate(&e.state.path, &payload(p.to_str().unwrap()))
}

fn assistant_line(text: &str) -> String {
    json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [ { "type": "text", "text": text } ] }
    })
    .to_string()
}

fn typed_line(text: &str) -> String {
    json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "turnOrigin": "human",
        "origin": { "kind": "human" },
        "promptSource": "typed",
        "message": { "role": "user", "content": text }
    })
    .to_string()
}

/// A message queued while a turn was running.
fn queued_command_line(prompt: &str, origin_kind: &str) -> String {
    json!({
        "type": "attachment",
        "attachment": {
            "type": "queued_command",
            "prompt": prompt,
            "commandMode": "prompt",
            "origin": { "kind": origin_kind },
            "humanTurn": origin_kind == "human",
            "source_uuid": "00000000-0000-0000-0000-000000000001",
            "delivery_id": "00000000-0000-0000-0000-000000000002"
        },
        "uuid": "00000000-0000-0000-0000-000000000003",
        "timestamp": "2026-12-23T00:00:00.000Z"
    })
    .to_string()
}

/// The `AskUserQuestion` tool_use and the real-shaped answer line.
fn ask_and_answer(question: &str, answer: &str) -> [String; 2] {
    let options = json!([{ "label": answer }, { "label": "別の選択肢" }]);
    let questions = json!([{ "question": question, "header": "確認", "options": options }]);
    let ask = json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [ {
            "type": "tool_use",
            "id": "toolu_ask_1",
            "name": "AskUserQuestion",
            "input": { "questions": questions }
        } ] }
    });
    let content = format!(
        "Your questions have been answered: \"{question}\"=\"{answer}\". You can now continue with these answers in mind."
    );
    let mut answers = serde_json::Map::new();
    answers.insert(question.to_string(), json!(answer));
    let reply = json!({
        "type": "user",
        "message": { "role": "user", "content": [ {
            "type": "tool_result",
            "tool_use_id": "toolu_ask_1",
            "content": content
        } ] },
        "toolUseResult": { "questions": questions, "answers": answers, "annotations": {} }
    });
    [ask.to_string(), reply.to_string()]
}

fn gate_on_answer(question: &str, answer: &str) -> Output {
    let [ask, reply] = ask_and_answer(question, answer);
    gate_on(&[typed_line("やって"), ask, reply])
}

/// Control: the phrase itself is a recognized stop when typed, so a RED on the
/// attachment case is about the transcript shape, not the wording.
#[test]
fn control_typed_midturn_phrase_is_a_stop() {
    let out = gate_on(&[typed_line(MIDTURN_STOP)]);
    assert_no_block(&out);
}

#[test]
fn queued_command_human_stop_is_a_stop() {
    let out = gate_on(&[
        typed_line("やって"),
        assistant_line("ok"),
        queued_command_line(MIDTURN_STOP, "human"),
    ]);
    assert_no_block(&out);
}

#[test]
fn ask_answer_stop_in_real_wrapper_is_a_stop() {
    let out = gate_on_answer("ここで止めてよいですか?", "止めて");
    assert_no_block(&out);
}

#[test]
fn queued_command_task_notification_is_not_a_stop() {
    let out = gate_on(&[
        typed_line("やって"),
        assistant_line("ok"),
        queued_command_line(MIDTURN_STOP, "task-notification"),
    ]);
    assert_block(&out);
}

#[test]
fn later_typed_non_stop_overrides_queued_stop() {
    let out = gate_on(&[
        typed_line("やって"),
        queued_command_line(MIDTURN_STOP, "human"),
        assistant_line("ok"),
        typed_line("続けて"),
    ]);
    assert_block(&out);
}

#[test]
fn ask_answer_continue_with_stop_word_in_question_is_not_a_stop() {
    let out = gate_on_answer(
        "ここで止めてもよいですか、それとも続けますか?",
        "残りの want を続ける",
    );
    assert_block(&out);
}

/// Same, but the question contains a sentence that reads as a stop request on
/// its own (「止めて。」). The question is the assistant's text, never the user's.
#[test]
fn ask_answer_continue_with_stop_sentence_in_question_is_not_a_stop() {
    let out = gate_on_answer(
        "いったん止めて。それとも残りを進めますか?",
        "残りの want を続ける",
    );
    assert_block(&out);
}
