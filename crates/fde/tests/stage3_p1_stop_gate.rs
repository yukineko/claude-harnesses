// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 1 (docs/DESIGN-fde-stage3-flow-integration.md): the
//! `fde stop-gate` Stop hook.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//!
//! Contract: the hook reads the Stop payload on stdin. For every target whose
//! owner.json names the payload's session, `fde report` must say 0 (ratified
//! and every requirement RED then GREEN). Any owned target that reports 1
//! makes the hook print `{"decision":"block","reason":...}` (naming the target
//! root, the incomplete requirement ids and `fde report`) and exit 0.
//! Targets owned by other sessions are ignored; no owned target means empty
//! stdout. Undeterminable (corrupt evidence of an owned target, missing
//! session_id) blocks, unless `stop_hook_active` is true, in which case the
//! hook allows with a visible `systemMessage` stating the reason.

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, parse_resolved, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

/// Run `fde stop-gate` with `payload` on stdin against `e`'s state dir.
fn stop_gate(state: &std::path::Path, payload: &Value) -> Output {
    let elsewhere = TempPlace::new("fde-stopgate-cwd-");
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

fn payload(session: &str, active: bool) -> Value {
    json!({
        "session_id": session,
        "stop_hook_active": active,
        "transcript_path": "/dev/null",
        "hook_event_name": "Stop",
    })
}

fn assert_exit0(out: &Output) {
    assert_eq!(code(out), Some(0), "stop-gate must exit 0: {}", show(out));
}

fn assert_silent(out: &Output) {
    assert_exit0(out);
    assert!(
        stdout(out).trim().is_empty(),
        "stdout must be empty: {}",
        show(out)
    );
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON value ({e}): {}", show(out)))
}

fn assert_block(out: &Output) -> String {
    assert_exit0(out);
    let v = json_of(out);
    assert_eq!(v["decision"], "block", "decision: {}", show(out));
    let reason = v["reason"].as_str().expect("reason string").to_string();
    assert!(!reason.trim().is_empty(), "reason non-empty");
    reason
}

fn ev(e: &Engagement, kind: &str, req: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", cmd])
}

/// Ratified target (owner = TEST_SESSION_ID), R1 RED with the flag absent.
/// Returns the engagement and the flag path/cmd for the later GREEN.
fn red_target() -> (Engagement, PathBuf, String) {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    assert_eq!(code(&ev(&e, "red", "R1", &cmd)), Some(0), "RED R1");
    (e, flag, cmd)
}

#[test]
fn owned_target_with_red_but_no_green_blocks_naming_req_and_report() {
    let (e, _flag, _cmd) = red_target();
    let out = stop_gate(&e.state.path, &payload(TEST_SESSION_ID, false));
    let reason = assert_block(&out);
    assert!(reason.contains("R1"), "reason names R1: {reason}");
    assert!(
        reason.contains("fde report"),
        "reason names `fde report`: {reason}"
    );
    assert!(
        reason.contains(e.root().to_str().unwrap()),
        "reason names the target root: {reason}"
    );
}

#[test]
fn owned_target_fully_red_then_green_allows_silently() {
    let (e, flag, cmd) = red_target();
    fs::write(&flag, "").unwrap();
    assert_eq!(code(&ev(&e, "green", "R1", &cmd)), Some(0), "GREEN R1");
    assert_eq!(code(&e.fde(&["report"])), Some(0), "report agrees: done");
    let out = stop_gate(&e.state.path, &payload(TEST_SESSION_ID, false));
    assert_silent(&out);
}

#[test]
fn target_owned_by_another_session_is_ignored() {
    let (e, _flag, _cmd) = red_target();
    let out = stop_gate(&e.state.path, &payload("some-other-session", false));
    assert_silent(&out);
}

#[test]
fn no_targets_at_all_allows_silently() {
    let state = TempPlace::new("fde-stopgate-empty-state-");
    let out = stop_gate(&state.path, &payload(TEST_SESSION_ID, false));
    assert_silent(&out);
}

fn corrupt_evidence(e: &Engagement) {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    let p = crate::common::target_dir_of(&e.state.path, key).join("evidence.json");
    assert!(
        p.exists(),
        "evidence.json exists after RED: {}",
        p.display()
    );
    fs::write(&p, b"{ this is not json").unwrap();
}

#[test]
fn corrupt_evidence_blocks_when_stop_hook_not_active() {
    let (e, _flag, _cmd) = red_target();
    corrupt_evidence(&e);
    let out = stop_gate(&e.state.path, &payload(TEST_SESSION_ID, false));
    assert_block(&out);
}

#[test]
fn corrupt_evidence_allows_with_system_message_when_stop_hook_active() {
    let (e, _flag, _cmd) = red_target();
    corrupt_evidence(&e);
    let out = stop_gate(&e.state.path, &payload(TEST_SESSION_ID, true));
    assert_exit0(&out);
    let v = json_of(&out);
    assert_ne!(
        v["decision"],
        "block",
        "must not block on re-entry: {}",
        show(&out)
    );
    let msg = v["systemMessage"].as_str().unwrap_or("");
    assert!(
        !msg.trim().is_empty(),
        "bounded allow must carry a systemMessage: {}",
        show(&out)
    );
}

#[test]
fn missing_session_id_blocks() {
    let (e, _flag, _cmd) = red_target();
    let p = json!({
        "stop_hook_active": false,
        "transcript_path": "/dev/null",
        "hook_event_name": "Stop",
    });
    let out = stop_gate(&e.state.path, &p);
    assert_block(&out);
}

#[test]
fn hooks_json_registers_stop_gate_under_stop() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let stop = v["hooks"]["Stop"]
        .as_array()
        .unwrap_or_else(|| panic!("hooks.json has no Stop array: {v}"));
    let found = stop.iter().any(|entry| {
        entry["hooks"].as_array().is_some_and(|hs| {
            hs.iter().any(|h| {
                h["command"]
                    .as_str()
                    .is_some_and(|c| c.contains("fde") && c.contains("stop-gate"))
            })
        })
    });
    assert!(found, "no Stop hook runs `fde stop-gate`: {stop:?}");
}
