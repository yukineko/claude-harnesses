// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog S7 (2026-12-16): a subagent's Bash cwd resets to the parent's cwd
//! (another project) on every call. The owner session, with the target
//! delivered and the review entry recorded, must still get a plain
//! `fde forget TARGET` allowed by the gate; a non-owner (or undeterminable)
//! caller stays denied. Run:
//! `cargo test -p fde --test backlog_20261216_s7_forget_other_project`.
//!
//! Fixture as tests/forget2_accepted.rs (`forget2_support::done()`); the gate
//! payload carries `session_id` (the shared `bash` helper hard-codes another
//! one), so the payload is built here.

mod common;
mod deliver_support;
mod forget2_support;

use common::{run_gate, TempRepo, TEST_SESSION_ID};
use forget2_support::*;
use serde_json::json;
use std::path::Path;
use std::process::Output;

fn bash_as(fx: &deliver_support::Fx, cwd: &Path, session: &str, cmd: &str) -> Output {
    let payload = json!({
        "session_id": session,
        "transcript_path": "/dev/null",
        "cwd": cwd.to_str().unwrap(),
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
    })
    .to_string();
    run_gate(cwd, &fx.state, payload.as_bytes())
}

#[test]
fn owner_session_delivered_forget_from_another_project_cwd_is_allowed() {
    let fx = done();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "owner session, delivered + review recorded, cwd = another project",
    );
}

#[test]
fn non_owner_session_delivered_forget_from_another_project_cwd_stays_denied() {
    let fx = done();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    let out = bash_as(&fx, &other.root, "sess-not-the-owner", &cmd);
    assert_eq!(
        common::code(&out),
        Some(2),
        "non-owner from another project must be denied: {}",
        common::show(&out)
    );
}

// ---- R1 acceptance (remaining). Denial controls: regression guards that must
// stay denied from another project's cwd (exit 2).

/// Gate verdict with the payload's `session_id` omitted (`None`) or set.
fn bash_session(fx: &deliver_support::Fx, cwd: &Path, session: Option<&str>, cmd: &str) -> Output {
    let mut p = json!({
        "transcript_path": "/dev/null",
        "cwd": cwd.to_str().unwrap(),
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
    });
    if let Some(s) = session {
        p["session_id"] = json!(s);
    }
    run_gate(cwd, &fx.state, p.to_string().as_bytes())
}

fn assert_exit2(out: &Output, what: &str) {
    assert_eq!(
        common::code(out),
        Some(2),
        "{what}: must be denied: {}",
        common::show(out)
    );
}

#[test]
fn unowned_target_without_owner_json_delivered_forget_from_another_project_is_denied() {
    let fx = done();
    std::fs::remove_file(fx.target_dir().join("owner.json")).unwrap();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "owner.json absent (Unowned)",
    );
}

#[test]
fn unparsable_owner_json_delivered_forget_from_another_project_is_denied() {
    let fx = done();
    std::fs::write(fx.target_dir().join("owner.json"), b"{ not json").unwrap();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "owner.json unparsable",
    );
}

#[test]
fn blank_owner_in_owner_json_delivered_forget_from_another_project_is_denied() {
    let fx = done();
    std::fs::write(
        fx.target_dir().join("owner.json"),
        br#"{"schema":1,"owner":"","registered_session":""}"#,
    )
    .unwrap();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "owner.json blank owner",
    );
}

#[test]
fn directory_as_owner_json_delivered_forget_from_another_project_is_denied() {
    let fx = done();
    let p = fx.target_dir().join("owner.json");
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "owner.json is a directory",
    );
}

#[test]
fn omitted_session_id_delivered_forget_from_another_project_is_denied() {
    let fx = done();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_session(&fx, &other.root, None, &cmd),
        "payload session_id omitted",
    );
}

#[test]
fn empty_session_id_delivered_forget_from_another_project_is_denied() {
    let fx = done();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_session(&fx, &other.root, Some(""), &cmd),
        "payload session_id empty",
    );
}

#[test]
fn zero_evidence_target_owner_session_forget_from_another_project_is_denied() {
    let fx = deliver_support::Fx::delegated(&deliver_support::std_spec());
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "zero evidence, owner session, another project",
    );
}

#[test]
fn evidence_but_not_delivered_owner_session_forget_from_another_project_is_denied() {
    let fx = pending();
    let other = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_exit2(
        &bash_as(&fx, &other.root, TEST_SESSION_ID, &cmd),
        "evidence, not delivered, owner session, another project",
    );
}
