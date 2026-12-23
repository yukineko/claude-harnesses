// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pre-push review finding F2 of 5cbe5a79: when an `AskUserQuestion` answer
//! line has no `toolUseResult.answers`, stop_intent falls back to the
//! `tool_result` body, so a stop sentence in the assistant-written question
//! reads as the user's stop although the user chose to continue (fail-open,
//! CLAUDE.md section 3). Helpers copied from
//! backlog_5cbe5a79_stop_intent_midturn.rs.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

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

/// The same answer line without `toolUseResult` (older transcripts have it).
fn gate_on_answer_without_structured(question: &str, answer: &str) -> Output {
    let [ask, reply] = ask_and_answer(question, answer);
    let mut reply: Value = serde_json::from_str(&reply).unwrap();
    reply.as_object_mut().unwrap().remove("toolUseResult");
    gate_on(&[typed_line("やって"), ask, reply.to_string()])
}

#[test]
#[ignore = "backlog: stop_intent body fallback reads the question text as the user's stop"]
fn body_fallback_does_not_read_the_question_as_a_stop() {
    let out = gate_on_answer_without_structured(
        "いったん止めて。それとも残りを進めますか?",
        "残りの want を続ける",
    );
    assert_block(&out);
}
