// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-fix1: `fde ask-record` requires the transcript proof in
//! EVERY case, also when `tool_input.answers` is absent or empty.
//! Run: `cargo test -p fde --test fix1_ask_proof`.
//!
//! Three recorders, each with its own marker and file: ratification
//! (`批准する` -> ask-approval.json), removal (`削除する` -> forget-approval.json);
//! the final confirmation (`同意する` -> accept-answer.json) is retired
//! (fde-delegate-all R7): its payloads record nothing. Three
//! payload shapes: `Filled` (what Claude Code really sends: the human's
//! answers copied into tool_input.answers), `Absent`, `Empty` (`{}`).
//!
//! "Nothing recorded" is checked by comparing the whole state dir before and
//! after, and by the hook's own words (exit 0, stderr says `nothing recorded`).
//! Every negative is followed, in the same fixture, by the positive payload
//! that must be recorded (a recorder that records nothing fails there).
//!
//! Controls (pass before the implementation): every positive, and every
//! negative whose payload is `Filled` except the question-text mismatch.
//!
//! Not tested (spec A5, left open on purpose): that the transcript file itself
//! is genuine, and that the human's tool_result line is in it.
//! Reading: the reason on stderr is `fde ask-record: nothing recorded ...`
//! (the existing wording); only that prefix is required, not the cause.

mod common;
mod deliver_support;
mod fix1_support;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::{code, fde_bin, show, snapshot_files, stderr, TempPlace};
use fix1_support::*;

const TOOL_USE_ID: &str = "toolu_PROOF";

#[derive(Clone, Copy, Debug)]
enum Kind {
    Ratify,
    Accept,
    Forget,
}
/// Re-anchored (fde-delegate-all R7/R10): the accept recorder is REMOVED, so
/// it is no longer one of the kinds that record a proven payload; it has its
/// own test below (a proven accept payload records nothing).
const KINDS: [Kind; 2] = [Kind::Ratify, Kind::Forget];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Filled,
    Absent,
    Empty,
}

struct Env {
    kind: Kind,
    cwd: PathBuf,
    state: PathBuf,
    question: String,
    answer: &'static str,
    file: PathBuf,
    work: PathBuf,
    _keep: Vec<Box<dyn std::any::Any>>,
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Env {
    fn new(kind: Kind) -> Env {
        let work = TempPlace::new("fde-proof-");
        match kind {
            Kind::Accept => {
                let fx = deliver_support::Fx::delegated(&deliver_support::std_spec());
                fx.complete();
                let q = format!(
                    "最終確認: この成果を受け入れますか? [fde-accept:{}:{}]",
                    fx.key,
                    fx.spec_fp()
                );
                Env {
                    kind,
                    cwd: fx.root.clone(),
                    state: fx.state.clone(),
                    question: q,
                    answer: "同意する",
                    file: fx.target_dir().join("accept-answer.json"),
                    work: work.path.clone(),
                    _keep: vec![Box::new(fx), Box::new(work)],
                }
            }
            Kind::Ratify | Kind::Forget => {
                let r = Reg::new();
                let (q, answer, name) = if matches!(kind, Kind::Ratify) {
                    let fp = sha(&fs::read(&r.spec).unwrap());
                    (
                        format!("R1 を批准しますか? [fde-ratify {} {fp} R1]", r.key),
                        "批准する",
                        "ask-approval.json",
                    )
                } else {
                    (
                        format!("この登録を削除しますか? [fde-forget {}]", r.key),
                        "削除する",
                        "forget-approval.json",
                    )
                };
                Env {
                    kind,
                    cwd: r.wt.clone(),
                    state: r.state.clone(),
                    question: q,
                    answer,
                    file: r.target_dir().join(name),
                    work: work.path.clone(),
                    _keep: vec![Box::new(r), Box::new(work)],
                }
            }
        }
    }

    fn questions(&self, text: &str) -> Value {
        json!([{"question": text, "header": "確認",
            "options": [{"label": self.answer, "description": "d"},
                        {"label": "いいえ", "description": "d"}],
            "multiSelect": false}])
    }

    /// The payload Claude Code would send after the human answered.
    fn payload(&self, shape: Shape, transcript: Option<&str>, id: Option<&str>) -> Value {
        let qs = self.questions(&self.question);
        let mut input = json!({"questions": qs.clone()});
        match shape {
            Shape::Filled => input["answers"] = json!({self.question.clone(): self.answer}),
            Shape::Empty => input["answers"] = json!({}),
            Shape::Absent => {}
        }
        let mut p = json!({
            "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
            "tool_input": input,
            "tool_response": {"questions": qs, "answers": {self.question.clone(): self.answer}, "annotations": {}}
        });
        if let Some(t) = transcript {
            p["transcript_path"] = json!(t);
        }
        if let Some(i) = id {
            p["tool_use_id"] = json!(i);
        }
        p
    }

    /// A transcript whose AskUserQuestion tool_use `id` has `original_input`
    /// (plus decoy lines, so the id is really what is looked up).
    fn transcript(&self, name: &str, id: &str, original_input: Value) -> String {
        let path = self.work.join(name);
        let lines = [
            json!({"type":"user","message":{"role":"user","content":"hi"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":"toolu_DECOY","name":"Bash","input":{"command":"ls"}}]}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":id,"name":"AskUserQuestion","input":original_input}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(&path, body).unwrap();
        path.to_str().unwrap().to_string()
    }

    /// The honest transcript: same id, same questions, no answers.
    fn good_transcript(&self) -> String {
        self.transcript(
            "good.jsonl",
            TOOL_USE_ID,
            json!({"questions": self.questions(&self.question)}),
        )
    }

    fn run(&self, payload: &Value) -> std::process::Output {
        let mut c = Command::new(fde_bin());
        c.current_dir(&self.cwd)
            .arg("ask-record")
            .env("FDE_STATE_DIR", &self.state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().unwrap();
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            code(&out),
            Some(0),
            "ask-record always exits 0: {}",
            show(&out)
        );
        out
    }

    fn recorded(&self) -> bool {
        self.file.is_file()
    }
}

/// Run `payload`; it must record nothing: exit 0, state dir unchanged, a stated reason.
fn expect_nothing(env: &Env, payload: &Value, what: &str, problems: &mut Vec<String>) {
    let before = snapshot_files(&env.state);
    let out = env.run(payload);
    let err = stderr(&out);
    if snapshot_files(&env.state) != before || env.recorded() {
        problems.push(format!(
            "{:?} / {what}: something was recorded (state dir changed)",
            env.kind
        ));
    }
    if !(err.contains("fde ask-record") && err.contains("nothing recorded")) {
        problems.push(format!(
            "{:?} / {what}: stderr must say `nothing recorded`: {err:?}",
            env.kind
        ));
    }
}

/// Run the honest payload; it must be recorded (the positive twin).
fn expect_recorded(env: &Env, shape: Shape, what: &str, problems: &mut Vec<String>) {
    let t = env.good_transcript();
    env.run(&env.payload(shape, Some(&t), Some(TOOL_USE_ID)));
    if !env.recorded() {
        problems.push(format!(
            "{:?} / {what}: the honest payload ({shape:?}) must be recorded",
            env.kind
        ));
    }
}

// ------------------------------------------------------------ positives (controls)

#[test]
fn a_proven_payload_is_recorded_in_every_kind_and_shape() {
    let mut problems = Vec::new();
    for kind in KINDS {
        for shape in [Shape::Filled, Shape::Absent, Shape::Empty] {
            let env = Env::new(kind);
            expect_recorded(&env, shape, "positive", &mut problems);
        }
    }
    assert_no_problems(problems);
}

/// Re-anchored (R7/R10; was `Accept` in `a_proven_payload_is_recorded_in_every_kind_and_shape`):
/// the final confirmation is abolished, an old `同意する` answer is ignored even
/// when every proof (transcript, tool_use_id, question marker) is perfect.
#[test]
fn a_fully_proven_old_accept_payload_records_nothing() {
    let mut problems = Vec::new();
    for shape in [Shape::Filled, Shape::Absent, Shape::Empty] {
        let env = Env::new(Kind::Accept);
        let before = snapshot_files(&env.state);
        let t = env.good_transcript();
        env.run(&env.payload(shape, Some(&t), Some(TOOL_USE_ID)));
        if env.recorded() || snapshot_files(&env.state) != before {
            problems.push(format!(
                "Accept / {shape:?}: the retired accept recorder wrote accept-answer.json or changed the state dir"
            ));
        }
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------ no transcript at all

#[test]
fn absent_answers_without_transcript_or_id_record_nothing() {
    let mut problems = Vec::new();
    for kind in KINDS {
        let env = Env::new(kind);
        expect_nothing(
            &env,
            &env.payload(Shape::Absent, None, None),
            "answers absent, no transcript_path, no tool_use_id",
            &mut problems,
        );
        expect_recorded(&env, Shape::Absent, "twin", &mut problems);
    }
    assert_no_problems(problems);
}

#[test]
fn empty_answers_without_transcript_or_id_record_nothing() {
    let mut problems = Vec::new();
    for kind in KINDS {
        let env = Env::new(kind);
        expect_nothing(
            &env,
            &env.payload(Shape::Empty, None, None),
            "answers `{}`, no transcript_path, no tool_use_id",
            &mut problems,
        );
        expect_recorded(&env, Shape::Empty, "twin", &mut problems);
    }
    assert_no_problems(problems);
}

#[test]
fn filled_answers_without_transcript_or_id_record_nothing() {
    // Control (passes today).
    let mut problems = Vec::new();
    for kind in KINDS {
        let env = Env::new(kind);
        expect_nothing(
            &env,
            &env.payload(Shape::Filled, None, None),
            "answers filled, no transcript",
            &mut problems,
        );
        expect_recorded(&env, Shape::Filled, "twin", &mut problems);
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------ a transcript that does not prove it

/// Unreadable transcript, no tool_use_id, unknown id, and a model's own input that carries answers.
fn broken_proofs(env: &Env, shape: Shape, problems: &mut Vec<String>) {
    let good = env.good_transcript();
    let missing = env.work.join("does-not-exist.jsonl");
    expect_nothing(
        env,
        &env.payload(shape, missing.to_str(), Some(TOOL_USE_ID)),
        &format!("{shape:?}: transcript unreadable"),
        problems,
    );
    expect_nothing(
        env,
        &env.payload(shape, Some(&good), None),
        &format!("{shape:?}: no tool_use_id"),
        problems,
    );
    expect_nothing(
        env,
        &env.payload(shape, Some(&good), Some("toolu_OTHER")),
        &format!("{shape:?}: id not in the transcript"),
        problems,
    );
    let mut with_answers = json!({"questions": env.questions(&env.question)});
    with_answers["answers"] = json!({env.question.clone(): env.answer});
    let t = env.transcript("answered.jsonl", TOOL_USE_ID, with_answers);
    expect_nothing(
        env,
        &env.payload(shape, Some(&t), Some(TOOL_USE_ID)),
        &format!("{shape:?}: the model's own tool_use already has answers"),
        problems,
    );
    expect_recorded(env, shape, "twin", problems);
}

#[test]
fn a_transcript_that_proves_nothing_records_nothing_when_answers_are_filled() {
    // Control (passes today): the existing contract of the filled shape.
    let mut problems = Vec::new();
    for kind in KINDS {
        broken_proofs(&Env::new(kind), Shape::Filled, &mut problems);
    }
    assert_no_problems(problems);
}

#[test]
fn a_transcript_that_proves_nothing_records_nothing_when_answers_are_absent_or_empty() {
    let mut problems = Vec::new();
    for kind in KINDS {
        for shape in [Shape::Absent, Shape::Empty] {
            broken_proofs(&Env::new(kind), shape, &mut problems);
        }
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------ the question must be the one asked

#[test]
fn an_answered_question_that_the_transcript_did_not_ask_is_not_recorded() {
    let mut problems = Vec::new();
    for kind in KINDS {
        for shape in [Shape::Filled, Shape::Absent] {
            let env = Env::new(kind);
            let other = env.transcript(
                "other-question.jsonl",
                TOOL_USE_ID,
                json!({"questions": env.questions("全く別の質問ですか?")}),
            );
            expect_nothing(
                &env,
                &env.payload(shape, Some(&other), Some(TOOL_USE_ID)),
                &format!("{shape:?}: the tool_use asked another question"),
                &mut problems,
            );
            expect_recorded(&env, shape, "twin", &mut problems);
        }
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------ the proof must be an AskUserQuestion call

/// A transcript line with the payload's id but another tool (`Bash`) whose
/// input merely carries the questions is not the model's AskUserQuestion call.
#[test]
fn a_tool_use_of_another_tool_with_the_same_id_proves_nothing() {
    let mut problems = Vec::new();
    for kind in KINDS {
        for shape in [Shape::Filled, Shape::Absent, Shape::Empty] {
            let env = Env::new(kind);
            let path = env.work.join("bash-line.jsonl");
            let line = json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":TOOL_USE_ID,"name":"Bash",
                 "input":{"command":"true","questions": env.questions(&env.question)}}]}});
            fs::write(&path, format!("{line}\n")).unwrap();
            expect_nothing(
                &env,
                &env.payload(shape, path.to_str(), Some(TOOL_USE_ID)),
                &format!("{shape:?}: the tool_use with this id is a Bash call"),
                &mut problems,
            );
            // control: the real AskUserQuestion line is still recorded.
            expect_recorded(&env, shape, "twin", &mut problems);
        }
    }
    assert_no_problems(problems);
}
