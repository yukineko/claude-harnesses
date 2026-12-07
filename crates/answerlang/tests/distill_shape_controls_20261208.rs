#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Intake 83819dd1 (gate audit 2026-12-08): 56 Stops were blocked with
//! "answerlang: the answer-language check could not run: no assistant text found
//! in the transcript", while the agent's real final answer (a ctxrot distill
//! note) was Japanese.
//!
//! Observed transcript shape (ec356662-..., 2026-11-15): the file read at Stop
//! time holds, after the last user entry, ONLY `thinking` / `tool_use` assistant
//! entries and `tool_result` user entries. The Japanese text entry was stamped
//! 141 ms before the Stop-hook feedback entry, i.e. the final text was not yet
//! readable from the file. All 56 events are dated 2026-11-12..15, before
//! answerlang 0.1.3 (2026-11-16) began judging payload `last_assistant_message`.
//!
//! What each test proves / does NOT prove:
//! * control (GREEN): with the observed shape, a Japanese `last_assistant_message`
//!   in the payload is judged and allowed, and an English one still blocks.
//! * control (GREEN): the same shape with NO `last_assistant_message` is
//!   undetermined and blocks (fail-closed, s.3). That is intended, so no RED.
//!   DOES NOT PROVE: that real Claude Code Stop payloads carry (or omit)
//!   `last_assistant_message` after a distill (UNVERIFIED - no raw payload
//!   capture exists), nor that the 56 events recur on 0.1.3+ (0 events after
//!   2026-11-15 in the audit data).
mod common;
use common::*;
use serde_json::{json, Value};

fn ja_env() -> Env {
    let env = Env::new();
    env.write_config(JA_CONFIG);
    env
}

fn thinking() -> Value {
    json!({"type":"assistant","isSidechain":false,
        "message":{"role":"assistant","content":[{"type":"thinking","thinking":"","signature":"x"}]}})
}
fn tool_use(id: &str) -> Value {
    json!({"type":"assistant","isSidechain":false,
        "message":{"role":"assistant","content":[{"type":"tool_use","id":id,"name":"Bash","input":{}}]}})
}
fn tool_result(id: &str) -> Value {
    json!({"type":"user","isSidechain":false,
        "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}})
}

/// The shape of the failing transcripts: no assistant text block at all.
fn distill_shape(env: &Env) -> std::path::PathBuf {
    env.transcript(
        "distill.jsonl",
        &[
            user("/distill"),
            thinking(),
            tool_use("toolu_1"),
            tool_result("toolu_1"),
            thinking(),
        ],
    )
}

fn payload(t: &std::path::Path, last: Option<&str>) -> Value {
    let mut p = json!({
        "session_id": "s-distill",
        "hook_event_name": "Stop",
        "stop_hook_active": false,
        "transcript_path": t.to_string_lossy(),
    });
    if let Some(m) = last {
        p["last_assistant_message"] = json!(m);
    }
    p
}

#[test]
fn control_distill_shape_with_japanese_payload_message_is_allowed() {
    let env = ja_env();
    let t = distill_shape(&env);
    let out = env.run(&["stop"], Some(&payload(&t, Some(&ja(300)))));
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(!out.is_block(), "stdout: {:?}", out.stdout);
}

#[test]
fn control_distill_shape_with_english_payload_message_still_blocks() {
    let env = ja_env();
    let t = distill_shape(&env);
    let out = env.run(&["stop"], Some(&payload(&t, Some(&en(300)))));
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(out.is_block(), "stdout: {:?}", out.stdout);
}

// Deliberately NO test asserting "allow" for the no-field + no-text case: with
// nothing to judge the gate is UNDETERMINED, and CLAUDE.md s.3 requires that to
// resolve to block. Such a test would assert fail-open. Intake 83819dd1 was
// therefore NOT promoted to a RED; see the report (needs-human / dismiss).
#[test]
fn control_distill_shape_without_payload_message_is_undetermined_block() {
    let env = ja_env();
    let t = distill_shape(&env);
    let out = env.run(&["stop"], Some(&payload(&t, None)));
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(out.is_block(), "stdout: {:?}", out.stdout);
    assert!(
        out.reason().contains("no assistant text found"),
        "reason: {:?}",
        out.reason()
    );
}
