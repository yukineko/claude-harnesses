// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24, security): a script / ex-command string passed to a writer
//! (vim -c, ex -c, python3 -c) names the remote trust store with `~` inside
//! quotes. bash does not expand it, but the program does (vim does).
//! word as a literal relative path and allows it. Found by the adversarial
//! verifier of fde-cad33b1d (round 5, G2). The gate only DECIDES here.
//!
//! Proves: the gate denies these forms. Does not prove: the deny reason.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-qt-state-");
    let cwd = TempPlace::new("fde-qt-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn assert_denied(cmd: &str) {
    let o = bash(cmd);
    assert_eq!(
        decision(&o).as_deref(),
        Some("deny"),
        "must be denied (writes the trust store): {cmd} / {o:?}"
    );
}

#[test]
#[ignore = "backlog RED(ffa2cd8e): 書き込みコマンドの script 文字列内の引用符付き ~ で trust store に届く"]
fn vim_ex_command_with_quoted_tilde_is_denied() {
    assert_denied("vim -c 'w ~/.harness/remote/trusted-keys' -c q /tmp/e");
}

#[test]
#[ignore = "backlog RED(ffa2cd8e): 書き込みコマンドの script 文字列内の引用符付き ~ で trust store に届く"]
fn ex_with_quoted_tilde_is_denied() {
    assert_denied("ex -sc 'w ~/.harness/remote/trusted-keys|q' /tmp/e");
}

/// Control: the unquoted `~` form is denied by this harness.
#[test]
fn control_unquoted_tilde_is_denied() {
    assert_denied("cp /tmp/e ~/.harness/remote/trusted-keys");
}
