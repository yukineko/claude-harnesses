// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog S7 (2026-12-16): a subagent's Bash cwd resets to the parent's cwd
//! (another project) on every call. The owner session, with the target
//! delivered and the review entry recorded, must still get a plain
//! `fde forget TARGET` allowed by the gate; a non-owner (or undeterminable)
//! caller stays denied. Run:
//! `cargo test -p fde --test backlog_20261216_s7_forget_other_project -- --ignored`.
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
#[ignore = "RED(backlog:S7): owner session's deliver-done `fde forget TARGET` from another project's cwd is denied (\"the call is from another project than the one the registration was made from\")"]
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
