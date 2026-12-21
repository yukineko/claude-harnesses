// Bin unit tests (no lib target): unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T6 of docs/specs/fde-multiplex.md (RED): the PostToolUse hook that records a human's answer to a
//! parked ask. Included from ask.rs by one line (like push_grant_tests.rs).
//! Run: `cargo test -p fde --bin fde mux_ask_`.
//!
//! TEST-AUTHOR CHOICES (the spec does not fix them; the implementer must follow or raise a spec gap):
//! * Entry point is the existing `record_at(payload, state_dir, home, now) -> Vec<String>`
//!   (spec §4.3 "generalise ask.rs"); the ask store is `<home>/.backlog/asks/<slug>/<id>.json`
//!   where `<id>` is the file stem (`<task>-<nanos>`), found by scanning every `<slug>` dir.
//! * Marker: `[mux-ask <id> <fp>]` anywhere in the question text. `fp` = the first 12 lowercase
//!   hex chars of sha256 of the record's `question` field (the verbatim parked text, marker not
//!   included). The record has no `fingerprint` field today (backlog 0.3.199), so the hook
//!   recomputes it from the record.
//! * Valid answer = exactly equal to one of the asked question's option labels (from the
//!   payload's tool_input.questions[].options[].label). The same transcript proof as the existing
//!   hook is required (the model's own AskUserQuestion tool_use with this tool_use_id).
//! * On success the record gets `status:"answered"` and `answer:<label>`; every other field is
//!   preserved; `consumed_at` stays unset. A success note contains "recorded the mux-ask answer".
//! * Any non-recording leaves the file byte-identical. When a valid, verified answer could not be
//!   written, a note containing "nothing recorded" is returned and no note claims success.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::record_at;

const TOOL_USE_ID: &str = "toolu_MUX";
const ID: &str = "task1-1700000000000000000";
const ASK_Q: &str = "どちらの方式にしますか?";
const LABEL_A: &str = "方式A を採用";
const LABEL_B: &str = "方式B を採用";
const OK_NOTE: &str = "recorded the mux-ask answer";

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn fp_of(question: &str) -> String {
    let h: String = Sha256::digest(question.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    h[..12].to_string()
}

struct Fx {
    _dir: tempfile::TempDir,
    home: PathBuf,
    state: PathBuf,
    transcript: PathBuf,
    rec: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("fde-mux-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        let state = root.join("state");
        let asks = home.join(".backlog").join("asks").join("proj-slug");
        fs::create_dir_all(&asks).unwrap();
        fs::create_dir_all(&state).unwrap();
        let rec = asks.join(format!("{ID}.json"));
        let record = json!({
            "task_id": "task1", "question": ASK_Q, "status": "open", "answer": null,
            "parked_by": "sess-driver", "parked_at": 1_700_000_000_i64, "consumed_at": null
        });
        fs::write(&rec, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
        Fx {
            transcript: root.join("transcript.jsonl"),
            _dir: dir,
            home,
            state,
            rec,
        }
    }

    fn asked(id: &str, fp: &str) -> String {
        format!("[mux-ask {id} {fp}] {ASK_Q}")
    }

    fn questions(question: &str) -> Value {
        json!([{"question": question, "header": "ask",
            "options": [{"label": LABEL_A, "description": "d"},
                        {"label": LABEL_B, "description": "d"}],
            "multiSelect": false}])
    }

    fn write_transcript(&self, question: &str) {
        let lines = [
            json!({"type":"user","message":{"role":"user","content":"hi"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":TOOL_USE_ID,"name":"AskUserQuestion",
                 "input":{"questions": Self::questions(question)}}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(&self.transcript, body).unwrap();
    }

    fn payload(&self, question: &str, answer: &str) -> Value {
        let qs = Self::questions(question);
        json!({
            "session_id": "sess-human", "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion", "tool_use_id": TOOL_USE_ID,
            "transcript_path": self.transcript.to_str().unwrap(),
            "tool_input": {"questions": qs.clone(), "answers": {question: answer}},
            "tool_response": {"questions": qs, "answers": {question: answer}, "annotations": {}}
        })
    }

    /// Honest run: transcript matches, hook payload carries `answer` for `question`.
    fn run(&self, question: &str, answer: &str) -> Vec<String> {
        self.write_transcript(question);
        record_at(
            &self.payload(question, answer).to_string(),
            &self.state,
            &self.home,
            Some(1_800_000_000),
        )
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.rec).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes()).unwrap()
    }
}

fn claims_success(notes: &[String]) -> bool {
    notes.iter().any(|n| n.contains(OK_NOTE))
}

#[test]
fn mux_ask_exact_label_records_answered() {
    let _g = lock();
    let fx = Fx::new();
    let notes = fx.run(&Fx::asked(ID, &fp_of(ASK_Q)), LABEL_A);
    let v = fx.json();
    assert_eq!(v["status"], "answered", "notes: {notes:?}");
    assert_eq!(v["answer"], LABEL_A);
    assert_eq!(v["task_id"], "task1");
    assert_eq!(v["question"], ASK_Q);
    assert_eq!(v["parked_by"], "sess-driver");
    assert!(
        v["consumed_at"].is_null(),
        "consumed_at must stay unset: {v}"
    );
    assert!(
        claims_success(&notes),
        "success must be reported: {notes:?}"
    );
}

#[test]
fn mux_ask_second_label_records_that_label() {
    let _g = lock();
    let fx = Fx::new();
    fx.run(&Fx::asked(ID, &fp_of(ASK_Q)), LABEL_B);
    let v = fx.json();
    assert_eq!(v["status"], "answered");
    assert_eq!(v["answer"], LABEL_B);
}

#[test]
fn mux_ask_label_mismatch_leaves_record_unchanged() {
    let _g = lock();
    for bad in [
        "方式A を採用 ",
        "方式a を採用",
        "方式A",
        "free text, not an option",
    ] {
        let fx = Fx::new();
        let before = fx.bytes();
        let notes = fx.run(&Fx::asked(ID, &fp_of(ASK_Q)), bad);
        assert_eq!(fx.bytes(), before, "answer {bad:?} must not record");
        assert!(!claims_success(&notes), "answer {bad:?}: {notes:?}");
    }
}

#[test]
fn mux_ask_empty_answer_leaves_record_unchanged() {
    let _g = lock();
    let fx = Fx::new();
    let before = fx.bytes();
    let notes = fx.run(&Fx::asked(ID, &fp_of(ASK_Q)), "");
    assert_eq!(fx.bytes(), before);
    assert!(!claims_success(&notes), "{notes:?}");
}

#[test]
fn mux_ask_wrong_fingerprint_leaves_record_unchanged() {
    let _g = lock();
    let fx = Fx::new();
    let before = fx.bytes();
    let notes = fx.run(&Fx::asked(ID, "000000000000"), LABEL_A);
    assert_eq!(fx.bytes(), before);
    assert!(!claims_success(&notes), "{notes:?}");
    // fingerprint of some OTHER text is also wrong
    let notes = fx.run(&Fx::asked(ID, &fp_of("別の質問")), LABEL_A);
    assert_eq!(fx.bytes(), before);
    assert!(!claims_success(&notes), "{notes:?}");
}

#[test]
fn mux_ask_unknown_id_leaves_record_unchanged() {
    let _g = lock();
    let fx = Fx::new();
    let before = fx.bytes();
    let notes = fx.run(&Fx::asked("nope-1", &fp_of(ASK_Q)), LABEL_A);
    assert_eq!(fx.bytes(), before);
    assert!(!claims_success(&notes), "{notes:?}");
}

#[test]
fn mux_ask_without_transcript_proof_leaves_record_unchanged() {
    let _g = lock();
    let fx = Fx::new();
    let before = fx.bytes();
    let q = Fx::asked(ID, &fp_of(ASK_Q));
    // no transcript written at all: the answers cannot be proven to come from the human's call
    let notes = record_at(
        &fx.payload(&q, LABEL_A).to_string(),
        &fx.state,
        &fx.home,
        Some(1_800_000_000),
    );
    assert_eq!(fx.bytes(), before);
    assert!(!claims_success(&notes), "{notes:?}");
}

#[cfg(unix)]
#[test]
fn mux_ask_unwritable_store_reports_failure_and_no_success() {
    use std::os::unix::fs::PermissionsExt;
    let _g = lock();
    let fx = Fx::new();
    let before = fx.bytes();
    let dir = fx.rec.parent().unwrap().to_path_buf();
    fs::set_permissions(&fx.rec, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let notes = fx.run(&Fx::asked(ID, &fp_of(ASK_Q)), LABEL_A);
    let after = fx.bytes();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&fx.rec, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        after, before,
        "an unwritable store must not change the record"
    );
    assert!(!claims_success(&notes), "must not claim success: {notes:?}");
    assert!(
        notes.iter().any(|n| n.contains("nothing recorded")),
        "failure must be reported, not silent: {notes:?}"
    );
}
