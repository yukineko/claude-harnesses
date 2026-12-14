#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED regression test (backlog; fde-delegate-all verdict finding F21 / spec
//! assumption A29, written by the test author, not the implementer).
//! Run: `cargo test -p fde --test backlog_20261213_pushgrant_gate_harmless_mention`.
//!
//! A29 accepts that the global deny of `fde push-grant` "can over-deny a
//! harmless mention (for example inside a commit message)". The verdict
//! (F21, CONFIRMED) deferred it to backlog p2. Contract fixed here: a Bash
//! command that only MENTIONS the words (a commit message, an echo, a grep)
//! and does not invoke `fde push-grant` is not denied by the gate. Every case
//! has a control in the same shape that really invokes it and stays denied.

mod common;
use common::{pretooluse_payload, run_gate, show, Engagement};
use serde_json::{json, Value};
use std::process::Output;

fn denied(out: &Output) -> bool {
    let v: Option<Value> = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).ok();
    let d = v
        .as_ref()
        .and_then(|v| v.get("hookSpecificOutput"))
        .and_then(|h| h.get("permissionDecision"))
        .and_then(Value::as_str);
    d == Some("deny") || out.status.code() == Some(2)
}

fn judge(command: &str) -> Output {
    let e = Engagement::ratified(&[("R1", "does a thing")]);
    let payload = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": command, "description": "fixture"}),
    );
    run_gate(e.root(), &e.state.path, payload.as_bytes())
}

#[test]
#[ignore = "RED(98431b12): gate denies a harmless push-grant mention"]
fn a_mention_of_push_grant_in_a_commit_message_is_not_denied() {
    let out = judge("git commit -m \"docs: explain what fde push-grant refuses\"");
    assert!(!denied(&out), "harmless mention was denied: {}", show(&out));
}

#[test]
#[ignore = "RED(98431b12): gate denies a harmless push-grant mention"]
fn a_mention_of_push_grant_in_an_echo_or_grep_is_not_denied() {
    for c in [
        "echo \"see fde push-grant in the README\"",
        "grep -n push-grant README.md",
    ] {
        let out = judge(c);
        assert!(
            !denied(&out),
            "{c}: harmless mention denied: {}",
            show(&out)
        );
    }
}

/// Implementer-added (98431b12): the excuse is narrow; shapes that execute
/// the verb stay denied.
#[test]
fn control_printing_shapes_that_execute_the_verb_stay_denied() {
    for c in [
        "echo \"fde push-grant --force\" | sh",
        "echo \"$(fde push-grant --force)\"",
        "echo hi; fde push-grant --force",
        "echo \"fde push-grant\" | xargs sh -c",
    ] {
        assert!(denied(&judge(c)), "{c}: must stay denied");
    }
}

#[test]
fn control_a_real_invocation_with_extra_flags_is_still_denied() {
    let out = judge("fde push-grant --delegated --force");
    assert!(
        denied(&out),
        "real invocation must stay denied: {}",
        show(&out)
    );
}
