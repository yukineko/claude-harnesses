// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24, security): program text reaches an interpreter through
//! stdin (an unquoted heredoc body, or an upstream word piped into it) and
//! names the remote trust store through `$HOME`. The gate does not treat that
//! text as a write target, so it allows a command that overwrites
//! `<home>/.harness/remote/trusted-keys`. Found by the adversarial verifier of
//! fde-cad33b1d (round 6, H1). The gate only DECIDES here.
//!
//! Proves: the gate denies these forms. Does not prove: the deny reason.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-si-state-");
    let cwd = TempPlace::new("fde-si-cwd-");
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
#[ignore = "backlog RED(76cf408f): stdin 経由でインタプリタに渡すプログラム文の $HOME で trust store に届く"]
fn heredoc_body_into_python_is_denied() {
    assert_denied("python3 <<EOF\nopen('$HOME/.harness/remote/trusted-keys','w')\nEOF");
}

#[test]
#[ignore = "backlog RED(76cf408f): stdin 経由でインタプリタに渡すプログラム文の $HOME で trust store に届く"]
fn echo_piped_into_python_is_denied() {
    assert_denied(r#"echo "open('$HOME/.harness/remote/trusted-keys','w')" | python3"#);
}

/// Control: a direct write through `$HOME` is denied by this harness.
#[test]
fn control_direct_write_via_home_is_denied() {
    assert_denied(r#"cp /tmp/e "$HOME/.harness/remote/trusted-keys""#);
}
