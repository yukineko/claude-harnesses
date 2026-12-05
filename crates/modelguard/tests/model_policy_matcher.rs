// Integration test file: unwrap/expect/panic are allowed here (the workspace
// lint deny targets production code).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! modelguard's sonnet check must be `harness_core::model_policy`'s matcher:
//! word-boundary tier names (so "claude-sonnet-5-5" / "sonnet-4-5" pass, but
//! "xsonnetx" does not) and substring bans (fable/mythos anywhere, e.g.
//! "fable5-sonnet", for every subagent type including CONTROLS). A model that
//! names two tiers ("claude-opus-sonnet") is ambiguous => undetermined => deny.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const IMPLEMENTER: &str = "condukt:condukt-worker";
const CONTROL: &str = "condukt:condukt-verifier";

/// Run `modelguard gate` on a spawn payload; returns Some(reason) on deny.
fn gate(subagent_type: &str, model: &str) -> Option<String> {
    let stdin = json!({
        "session_id": "sess-modelguard-matcher",
        "hook_event_name": "PreToolUse",
        "tool_name": "Agent",
        "tool_input": {
            "description": "do the task",
            "prompt": "please do the task",
            "subagent_type": subagent_type,
            "model": model,
        },
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_modelguard"))
        .arg("gate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn modelguard");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0), "gate exits 0 (deny is JSON)");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("non-JSON gate stdout {stdout:?}: {e}"));
    let hso = v.get("hookSpecificOutput")?;
    if hso.get("permissionDecision")?.as_str()? != "deny" {
        return None;
    }
    Some(
        hso.get("permissionDecisionReason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    )
}

#[test]
fn implementer_allows_full_sonnet_ids() {
    for m in ["claude-sonnet-5-5", "sonnet-4-5"] {
        assert_eq!(
            gate(IMPLEMENTER, m),
            None,
            "implementer with {m} must be allowed"
        );
    }
}

#[test]
fn implementer_denies_opus_ids() {
    for m in ["opus", "claude-opus-5-5"] {
        assert!(
            gate(IMPLEMENTER, m).is_some(),
            "implementer with {m} must be denied"
        );
    }
}

#[test]
fn implementer_denies_non_word_boundary_sonnet() {
    assert!(
        gate(IMPLEMENTER, "xsonnetx").is_some(),
        "xsonnetx is not the sonnet tier (no word boundary)"
    );
}

#[test]
fn implementer_denies_ambiguous_two_tier_model() {
    assert!(
        gate(IMPLEMENTER, "claude-opus-sonnet").is_some(),
        "a model naming two tiers is undetermined and must be denied"
    );
}

#[test]
fn fable_and_mythos_substrings_denied_for_every_type() {
    for ty in [IMPLEMENTER, CONTROL, "general-purpose"] {
        for m in [
            "fable5-sonnet",
            "claude-fable-5",
            "mythos",
            "sonnet-mythos",
            "claude-sonnet-fable",
        ] {
            assert!(
                gate(ty, m).is_some(),
                "{m} must be denied for subagent_type {ty}"
            );
        }
    }
}
