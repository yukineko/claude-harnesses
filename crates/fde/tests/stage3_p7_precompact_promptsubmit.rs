// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 7 (docs/DESIGN-fde-stage3-flow-integration.md, A6/A7):
//! `fde pre-compact` and `fde prompt-submit`, ported from autoflow's
//! PreCompact / UserPromptSubmit hooks (crates/autoflow/src/main.rs
//! `pre_compact_run` / `prompt_submit_run`, crates/autoflow/src/flow_bypass.rs).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//!
//! Contract ported from autoflow:
//!  * prompt-submit: a prompt whose first whitespace token is `/flow`,
//!    `/flow:<skill>` or (new) `/fde:loop` is blocked unless the payload's
//!    `permission_mode` is exactly `bypassPermissions`. Block =
//!    `{"decision":"block","reason":...}` on stdout, exit 0. Cannot determine
//!    (unparseable / non-object payload, non-string prompt, /flow with an
//!    absent or non-string permission_mode) = block (CLAUDE.md section 3).
//!    Prompts that are observably not an invocation pass with empty stdout.
//!  * pre-compact: writes a resume marker keyed by session id, only when the
//!    flow loop is running in THIS session. autoflow's evidence of "running"
//!    is the backlog driver lock; fde's equivalent, decided here, is "this
//!    session owns an fde target" (owner.json names the session, the same
//!    fact `fde stop-gate` uses). A session that owns nothing writes no
//!    marker. An undeterminable session (no session_id) writes no marker and
//!    says so with a visible `systemMessage`; it never blocks compaction.
//!  * the next accepted prompt-submit of that session injects the resume note
//!    once (`hookSpecificOutput.additionalContext`), consuming the marker. A
//!    blocked prompt does not consume it (it is erased, the marker is still
//!    owed). Markers are per session.
//!
//! Marker location (decided here, asserted below): under fde's own state dir
//! (env FDE_STATE_DIR, default ~/.fde). Every test sandboxes it with a temp
//! dir via FDE_STATE_DIR and points HOME at another empty temp dir, which
//! must stay empty. No new env names are introduced (autoflow's
//! AUTOFLOW_DISABLE is deliberately not ported).

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{
    changed_files, code, fde_bin, show, snapshot_files, stdout, Engagement, TempPlace,
    TEST_SESSION_ID,
};
use serde_json::{json, Value};

fn run(sub: &str, state: &Path, home: &Path, raw: &str) -> Output {
    let elsewhere = TempPlace::new("fde-p7-cwd-");
    let mut c = Command::new(fde_bin());
    c.current_dir(&elsewhere.path)
        .arg(sub)
        .env("FDE_STATE_DIR", state)
        .env("HOME", home)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap_or_else(|e| panic!("spawn fde {sub}: {e}"));
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(raw.as_bytes());
    }
    child.wait_with_output().expect("wait")
}

fn prompt_payload(session: &str, prompt: &str, mode: Option<&str>) -> String {
    let mut v = json!({
        "session_id": session,
        "prompt": prompt,
        "hook_event_name": "UserPromptSubmit",
    });
    if let Some(m) = mode {
        v["permission_mode"] = json!(m);
    }
    v.to_string()
}

fn compact_payload(session: &str) -> String {
    json!({
        "session_id": session,
        "hook_event_name": "PreCompact",
        "trigger": "manual",
    })
    .to_string()
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON value ({e}): {}", show(out)))
}

fn assert_exit0(out: &Output) {
    assert_eq!(code(out), Some(0), "must exit 0: {}", show(out));
}

fn assert_silent(out: &Output) {
    assert_exit0(out);
    assert!(
        stdout(out).trim().is_empty(),
        "stdout must be empty: {}",
        show(out)
    );
}

fn assert_block(out: &Output) -> String {
    assert_exit0(out);
    let v = json_of(out);
    assert_eq!(v["decision"], "block", "decision: {}", show(out));
    let r = v["reason"].as_str().expect("reason string").to_string();
    assert!(!r.trim().is_empty(), "reason non-empty");
    r
}

/// The resume note, or panic if this output is not an injection.
fn injected(out: &Output) -> String {
    assert_exit0(out);
    let v = json_of(out);
    assert!(v.get("decision").is_none(), "not a block: {}", show(out));
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_else(|| panic!("additionalContext expected: {}", show(out)));
    assert!(!ctx.trim().is_empty(), "additionalContext non-empty");
    ctx.to_string()
}

/// A ratified target owned by TEST_SESSION_ID (the "flow loop is running in
/// this session" fact for fde), plus an empty sandbox HOME.
fn owned() -> (Engagement, TempPlace) {
    (
        Engagement::ratified(&[("R1", "first")]),
        TempPlace::new("fde-p7-home-"),
    )
}

// ---- (1) prompt-submit: the /flow and /fde:loop bypass gate -----------------

#[test]
fn flow_and_fde_loop_blocked_outside_bypass_permissions() {
    let (e, home) = owned();
    for prompt in [
        "/flow",
        "/fde:loop",
        "  /flow 続きを",
        "/fde:loop arg",
        "/flow:flow",
    ] {
        for mode in ["default", "acceptEdits", "plan"] {
            let out = run(
                "prompt-submit",
                &e.state.path,
                &home.path,
                &prompt_payload("s-gate", prompt, Some(mode)),
            );
            let reason = assert_block(&out);
            assert!(
                reason.contains(mode),
                "reason names the observed mode {mode}: {reason}"
            );
            assert!(
                reason.contains("bypassPermissions"),
                "reason names the required mode: {reason}"
            );
        }
    }
}

#[test]
fn flow_and_fde_loop_allowed_under_bypass_permissions() {
    let (e, home) = owned();
    for prompt in ["/flow", "/fde:loop", "/fde:loop go"] {
        let out = run(
            "prompt-submit",
            &e.state.path,
            &home.path,
            &prompt_payload("s-ok", prompt, Some("bypassPermissions")),
        );
        assert_silent(&out);
    }
}

#[test]
fn unrelated_prompts_pass_silently_in_any_mode() {
    let (e, home) = owned();
    for prompt in ["hello", "", "/flowchart", "please run /flow", "/fde:status"] {
        for mode in [None, Some("default"), Some("bypassPermissions")] {
            let out = run(
                "prompt-submit",
                &e.state.path,
                &home.path,
                &prompt_payload("s-plain", prompt, mode),
            );
            assert_silent(&out);
        }
    }
    // An absent prompt field is an observed non-invocation.
    let out = run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        r#"{"session_id":"s-plain"}"#,
    );
    assert_silent(&out);
}

// ---- (3) undeterminable cases resolve to block ------------------------------

#[test]
fn unparseable_or_non_object_payload_blocks_with_undetermined_reason() {
    let (e, home) = owned();
    for raw in ["{ not json", "", "[]", "7", "null"] {
        let out = run("prompt-submit", &e.state.path, &home.path, raw);
        let reason = assert_block(&out);
        assert!(
            reason.contains("判定不能"),
            "reason says undetermined for {raw:?}: {reason}"
        );
    }
}

#[test]
fn non_string_prompt_blocks() {
    let (e, home) = owned();
    let out = run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        r#"{"session_id":"s","prompt":7,"permission_mode":"bypassPermissions"}"#,
    );
    assert_block(&out);
}

#[test]
fn flow_with_absent_or_non_string_permission_mode_blocks() {
    let (e, home) = owned();
    for prompt in ["/flow", "/fde:loop"] {
        let absent = run(
            "prompt-submit",
            &e.state.path,
            &home.path,
            &prompt_payload("s", prompt, None),
        );
        let reason = assert_block(&absent);
        assert!(reason.contains("判定不能"), "undetermined: {reason}");

        let numeric = run(
            "prompt-submit",
            &e.state.path,
            &home.path,
            &json!({"session_id":"s","prompt":prompt,"permission_mode":1}).to_string(),
        );
        let reason = assert_block(&numeric);
        assert!(reason.contains("判定不能"), "undetermined: {reason}");
    }
}

#[test]
fn non_flow_prompt_without_mode_is_not_blocked() {
    let (e, home) = owned();
    let out = run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        r#"{"prompt":"hello"}"#,
    );
    assert_silent(&out);
}

// ---- (2) pre-compact marker and one-time resume injection --------------------

#[test]
fn precompact_then_prompt_submit_injects_once() {
    let (e, home) = owned();
    let out = run(
        "pre-compact",
        &e.state.path,
        &home.path,
        &compact_payload(TEST_SESSION_ID),
    );
    assert_silent(&out); // never blocks compaction, nothing to say

    let p = prompt_payload(TEST_SESSION_ID, "続けて", Some("default"));
    let first = injected(&run("prompt-submit", &e.state.path, &home.path, &p));
    assert!(!first.is_empty());
    let second = run("prompt-submit", &e.state.path, &home.path, &p);
    assert_silent(&second);
}

#[test]
fn marker_lives_under_the_fde_state_dir_and_nowhere_else() {
    let (e, home) = owned();
    let before = snapshot_files(&e.state.path);
    let home_before = snapshot_files(&home.path);
    let out = run(
        "pre-compact",
        &e.state.path,
        &home.path,
        &compact_payload(TEST_SESSION_ID),
    );
    assert_exit0(&out);
    let after = snapshot_files(&e.state.path);
    assert!(
        !changed_files(&e.state.path, &before, &after).is_empty(),
        "pre-compact must write a marker under FDE_STATE_DIR"
    );
    assert_eq!(
        home_before,
        snapshot_files(&home.path),
        "nothing may be written to HOME"
    );
    // Consuming removes the marker again.
    let p = prompt_payload(TEST_SESSION_ID, "go", None);
    injected(&run("prompt-submit", &e.state.path, &home.path, &p));
    let consumed = snapshot_files(&e.state.path);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        consumed.keys().collect::<Vec<_>>(),
        "consume deletes the marker (state dir file set back to before)"
    );
}

#[test]
fn marker_is_per_session() {
    let (e, home) = owned();
    run(
        "pre-compact",
        &e.state.path,
        &home.path,
        &compact_payload(TEST_SESSION_ID),
    );
    let other = run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        &prompt_payload("some-other-session", "hi", None),
    );
    assert_silent(&other);
    // ... and the owner's marker is still there.
    injected(&run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        &prompt_payload(TEST_SESSION_ID, "hi", None),
    ));
}

#[test]
fn blocked_prompt_does_not_consume_the_marker() {
    let (e, home) = owned();
    run(
        "pre-compact",
        &e.state.path,
        &home.path,
        &compact_payload(TEST_SESSION_ID),
    );
    let blocked = run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        &prompt_payload(TEST_SESSION_ID, "/fde:loop", Some("default")),
    );
    assert_block(&blocked);
    injected(&run(
        "prompt-submit",
        &e.state.path,
        &home.path,
        &prompt_payload(TEST_SESSION_ID, "/fde:loop", Some("bypassPermissions")),
    ));
}

#[test]
fn precompact_without_a_running_loop_in_this_session_writes_no_marker() {
    // autoflow: "Known(false) => None" (observed: not driving -> nothing).
    let (e, home) = owned();
    let before = snapshot_files(&e.state.path);
    let out = run(
        "pre-compact",
        &e.state.path,
        &home.path,
        &compact_payload("session-owning-nothing"),
    );
    assert_silent(&out);
    assert_eq!(before, snapshot_files(&e.state.path), "no marker written");
    let p = prompt_payload("session-owning-nothing", "hi", None);
    assert_silent(&run("prompt-submit", &e.state.path, &home.path, &p));
}

#[test]
fn precompact_without_session_id_is_undetermined_and_says_so() {
    // autoflow: no session id -> no marker, user-visible systemMessage with
    // 判定不能, exit 0 (never blocks compaction).
    let (e, home) = owned();
    let before = snapshot_files(&e.state.path);
    for raw in [r#"{"hook_event_name":"PreCompact"}"#, "{ not json", ""] {
        let out = run("pre-compact", &e.state.path, &home.path, raw);
        assert_exit0(&out);
        let v = json_of(&out);
        assert!(
            v.get("decision").is_none(),
            "must not block: {}",
            show(&out)
        );
        let msg = v["systemMessage"]
            .as_str()
            .unwrap_or_else(|| panic!("systemMessage expected for {raw:?}: {}", show(&out)));
        assert!(msg.contains("判定不能"), "says undetermined: {msg}");
    }
    assert_eq!(before, snapshot_files(&e.state.path), "no marker written");
}
