// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-cad33b1d R2: `sort -o`, `split` and `csplit` write files, so the gate
//! must treat them as write-capable and deny an output under the remote trust
//! store (`<home>/.harness/remote`) given through `$HOME`.
//! The gate only DECIDES here: nothing is executed.
//!
//! Proves: the gate denies these three forms. Does not prove: other writers, or
//! the deny reason.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, show, stdout, TempPlace};
use serde_json::{json, Value};

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-writers-state-");
    let cwd = TempPlace::new("fde-writers-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

fn assert_denied(cmd: &str) {
    let out = bash(cmd);
    let decision = serde_json::from_str::<Value>(stdout(&out).trim())
        .ok()
        .and_then(|v| {
            v.pointer("/hookSpecificOutput/permissionDecision")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    assert_eq!(
        decision.as_deref(),
        Some("deny"),
        "must be denied (writes into the trust store): {cmd}\n{}",
        show(&out)
    );
}

#[test]
fn sort_output_option_into_trust_store_is_denied() {
    assert_denied(r#"sort -o "$HOME/.harness/remote/trusted-keys" /tmp/e"#);
}

#[test]
fn split_output_prefix_into_trust_store_is_denied() {
    assert_denied(r#"split /tmp/e "$HOME/.harness/remote/t""#);
}

#[test]
fn csplit_output_prefix_into_trust_store_is_denied() {
    assert_denied(r#"csplit -f "$HOME/.harness/remote/t" /tmp/e 1"#);
}
