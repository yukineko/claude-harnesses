// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t14 R1: `fde stop-gate` downgrades a block to a `systemMessage` advisory
//! when the Stop payload's `background_tasks` is an array with >= 1 element, and
//! records every such downgrade in `<state dir>/stop-advisory.jsonl`.
//! Run: `cargo test -p fde --test t14_r1_stop_gate_background_tasks`.
//!
//! Assumptions the implementer must honour (the spec gives only an example name):
//! - the ledger is `<state dir>/stop-advisory.jsonl`, one JSON object per line holding the
//!   session id, the target root, the background_tasks count (a JSON number) and a time;
//! - the advisory message contains the target root, "not done" or "未完了", and the count;
//! - `fde report` prints "advisory" (any case) with the count and the last ledger time value.
//!
//! Not proven here: the stop_gate.rs outcome-table doc update (prose). The "no
//! SubagentStart/SubagentStop hook" item is checked only against hooks.json.

mod common;
mod stage3_p4_support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, parse_resolved, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};
use stage3_p4_support::Fixture;

const LEDGER: &str = "stop-advisory.jsonl";

fn stop_gate(state: &Path, payload: &Value) -> Output {
    let elsewhere = TempPlace::new("fde-t14r1-cwd-");
    // P-wants (wants-order R5): the payload carries `cwd`, here the temp dir
    // with no .backlog/wants.toml.
    let mut payload = payload.clone();
    payload["cwd"] = json!(elsewhere.path.to_string_lossy());
    let mut child = Command::new(fde_bin())
        .current_dir(&elsewhere.path)
        .arg("stop-gate")
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde stop-gate");
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes());
    child.wait_with_output().expect("wait fde stop-gate")
}

fn payload_with(bg: Option<Value>) -> Value {
    let mut p = json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": false,
        "transcript_path": "/dev/null",
        "hook_event_name": "Stop",
    });
    if let Some(v) = bg {
        p["background_tasks"] = v;
    }
    p
}

fn tasks(n: usize) -> Value {
    Value::Array((0..n).map(|i| json!({"id": format!("t{i}")})).collect())
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON value ({e}): {}", show(out)))
}

fn assert_block(out: &Output) -> Value {
    assert_eq!(code(out), Some(0), "exit 0: {}", show(out));
    let v = json_of(out);
    assert_eq!(v["decision"], "block", "decision: {}", show(out));
    assert!(
        !v["reason"].as_str().unwrap_or("").trim().is_empty(),
        "reason: {}",
        show(out)
    );
    v
}

fn assert_advisory(out: &Output, root: &Path, n: usize) {
    assert_eq!(code(out), Some(0), "exit 0: {}", show(out));
    let v = json_of(out);
    assert!(
        v.get("decision").is_none(),
        "no decision key: {}",
        show(out)
    );
    let msg = v["systemMessage"]
        .as_str()
        .unwrap_or_else(|| panic!("systemMessage string expected: {}", show(out)));
    assert!(msg.contains(root.to_str().unwrap()), "names root: {msg}");
    assert!(
        msg.contains("not done") || msg.contains("未完了"),
        "says not done: {msg}"
    );
    assert!(msg.contains(&n.to_string()), "carries the count {n}: {msg}");
}

fn red_target() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));
    e
}

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn ledger_lines(state: &Path) -> Vec<Value> {
    fs::read_to_string(state.join(LEDGER))
        .unwrap_or_default()
        .lines()
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("ledger line not JSON ({e}): {l}"))
        })
        .collect()
}

// ---- advisory

#[test]
fn background_tasks_downgrade_block_to_system_message_only() {
    let e = red_target();
    let out = stop_gate(&e.state.path, &payload_with(Some(tasks(3))));
    assert_advisory(&out, e.root(), 3);
}

#[test]
fn single_background_task_is_enough() {
    let e = red_target();
    let out = stop_gate(&e.state.path, &payload_with(Some(tasks(1))));
    assert_advisory(&out, e.root(), 1);
}

#[test]
fn empty_background_tasks_blocks_like_before() {
    let e = red_target();
    let with_empty = stop_gate(&e.state.path, &payload_with(Some(json!([]))));
    let without = stop_gate(&e.state.path, &payload_with(None));
    let v = assert_block(&with_empty);
    assert!(v["reason"].as_str().unwrap().contains("R1"));
    assert_eq!(
        stdout(&with_empty),
        stdout(&without),
        "empty array == historical block output"
    );
}

#[test]
fn missing_key_blocks() {
    let e = red_target();
    assert_block(&stop_gate(&e.state.path, &payload_with(None)));
}

#[test]
fn string_blocks() {
    let e = red_target();
    assert_block(&stop_gate(
        &e.state.path,
        &payload_with(Some(json!("running"))),
    ));
}

#[test]
fn number_blocks() {
    let e = red_target();
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(json!(2)))));
}

#[test]
fn null_blocks() {
    let e = red_target();
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(Value::Null))));
}

#[test]
fn object_blocks() {
    let e = red_target();
    assert_block(&stop_gate(
        &e.state.path,
        &payload_with(Some(json!({"a": 1}))),
    ));
}

// ---- ledger

#[test]
fn advisory_appends_one_ledger_line_per_stop() {
    let e = red_target();
    stop_gate(&e.state.path, &payload_with(Some(tasks(2))));
    let lines = ledger_lines(&e.state.path);
    assert_eq!(lines.len(), 1, "one line after one advisory");
    let l = &lines[0];
    let obj = l.as_object().expect("ledger line is an object");
    assert!(obj.len() >= 4, "session, root, count, time: {l}");
    let flat = l.to_string();
    assert!(flat.contains(TEST_SESSION_ID), "session in ledger: {l}");
    assert!(
        flat.contains(e.root().to_str().unwrap()),
        "root in ledger: {l}"
    );
    assert!(
        obj.values().any(|v| v == &json!(2)),
        "count 2 as number: {l}"
    );
    stop_gate(&e.state.path, &payload_with(Some(tasks(2))));
    assert_eq!(
        ledger_lines(&e.state.path).len(),
        2,
        "appended, not rewritten"
    );
}

#[test]
fn block_does_not_write_the_ledger() {
    let e = red_target();
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(json!([])))));
    assert!(
        ledger_lines(&e.state.path).is_empty(),
        "no advisory, no ledger line"
    );
}

#[test]
fn ledger_append_failure_blocks() {
    let e = red_target();
    // A directory where the ledger file must be: appending fails.
    fs::create_dir(e.state.path.join(LEDGER)).unwrap();
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(tasks(2)))));
}

// ---- fail-closed

#[test]
fn corrupt_owner_json_blocks_even_with_background_tasks() {
    let e = red_target();
    fs::write(target_dir(&e).join("owner.json"), b"{ not json").unwrap();
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(tasks(2)))));
}

#[test]
fn unreadable_owner_json_blocks_even_with_background_tasks() {
    let e = red_target();
    let p = target_dir(&e).join("owner.json");
    fs::remove_file(&p).unwrap();
    fs::create_dir(&p).unwrap(); // present but not a readable file
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(tasks(2)))));
}

#[test]
fn corrupt_evidence_blocks_even_with_background_tasks() {
    let e = red_target();
    fs::write(target_dir(&e).join("evidence.json"), b"{ this is not json").unwrap();
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(tasks(2)))));
}

#[test]
fn missing_session_id_blocks_even_with_background_tasks() {
    let e = red_target();
    let mut p = payload_with(Some(tasks(2)));
    p.as_object_mut().unwrap().remove("session_id");
    assert_block(&stop_gate(&e.state.path, &p));
}

#[test]
fn target_enumeration_failure_blocks_even_with_background_tasks() {
    let e = red_target();
    let t = crate::common::scoped_targets_dir(&e.state.path);
    fs::rename(&t, e.state.path.join("targets.bak")).unwrap();
    fs::write(&t, b"not a directory").unwrap(); // read_dir(targets) fails
    assert_block(&stop_gate(&e.state.path, &payload_with(Some(tasks(2)))));
}

// ---- P-driver wins

#[test]
fn p_driver_block_beats_advisory() {
    let e = red_target();
    let mut f = Fixture::for_session(TEST_SESSION_ID);
    f.state = e.state.path.clone();
    f.live_with_task();
    let mut p = f.payload(false);
    p["background_tasks"] = tasks(2);
    f.run_with_payload(&p).assert_block();
}

// ---- report

#[test]
fn report_shows_advisory_count_and_last_time() {
    let e = red_target();
    stop_gate(&e.state.path, &payload_with(Some(tasks(2))));
    stop_gate(&e.state.path, &payload_with(Some(tasks(2))));
    let lines = ledger_lines(&e.state.path);
    assert_eq!(lines.len(), 2, "ledger has both advisories");
    let r = e.fde(&["report"]);
    let text = format!("{}{}", stdout(&r), String::from_utf8_lossy(&r.stderr));
    assert!(
        text.to_lowercase().contains("advisory"),
        "report mentions advisory: {text}"
    );
    assert!(
        text.contains('2'),
        "report carries the advisory count: {text}"
    );
    // The last time: a field of the last line that is neither session, root nor the task count.
    let root = e.root().to_str().unwrap().to_string();
    let time_like: Vec<String> = lines[1]
        .as_object()
        .unwrap()
        .values()
        .filter(|v| {
            let s = v.to_string();
            *v != &json!(2) && !s.contains(TEST_SESSION_ID) && !s.contains(&root)
        })
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
        })
        .collect();
    assert!(
        !time_like.is_empty(),
        "ledger line has a time field: {:?}",
        lines[1]
    );
    assert!(
        time_like.iter().any(|t| text.contains(t)),
        "report shows the last advisory time {time_like:?}: {text}"
    );
}

// ---- no subagent hooks

#[test]
fn hooks_json_has_no_subagent_hooks() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let hooks = v["hooks"].as_object().unwrap();
    assert!(!hooks.contains_key("SubagentStart") && !hooks.contains_key("SubagentStop"));
}
