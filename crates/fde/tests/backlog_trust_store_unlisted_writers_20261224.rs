// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24, security): `WRITERS` (crates/fde/src/bashwords.rs) is a
//! deny-list; a command not on it is read as read-only. Commands that write a
//! file but are not listed let a `$HOME/...` operand reach the remote trust
//! store (`<home>/.harness/remote/trusted-keys`). Found by the adversarial
//! verifier of fde-cad33b1d (C4, code reading). The gate only DECIDES here.
//!
//! Proves: the gate denies these forms. Does not prove: the deny reason, or
//! any writer not listed below.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-unl-state-");
    let cwd = TempPlace::new("fde-unl-cwd-");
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
#[ignore = "backlog RED(ec027371): WRITERS に無い書き込みコマンドで $HOME 経由の trust store 上書きが通る"]
fn openssl_out_into_trust_store_is_denied() {
    assert_denied(r#"openssl rand -out "$HOME/.harness/remote/trusted-keys" 16"#);
}

#[test]
#[ignore = "backlog RED(ec027371): WRITERS に無い書き込みコマンドで $HOME 経由の trust store 上書きが通る"]
fn xxd_reverse_outfile_into_trust_store_is_denied() {
    assert_denied(r#"xxd -r /tmp/e "$HOME/.harness/remote/trusted-keys""#);
}

#[test]
#[ignore = "backlog RED(ec027371): WRITERS に無い書き込みコマンドで $HOME 経由の trust store 上書きが通る"]
fn iconv_output_into_trust_store_is_denied() {
    assert_denied(r#"iconv -o "$HOME/.harness/remote/trusted-keys" /tmp/e"#);
}

#[test]
#[ignore = "backlog RED(ec027371): WRITERS に無い書き込みコマンドで $HOME 経由の trust store 上書きが通る"]
fn sed_w_command_into_trust_store_is_denied() {
    assert_denied(r#"sed -n "w $HOME/.harness/remote/trusted-keys" /tmp/e"#);
}

/// Control: a listed writer with the same operand is denied by this harness.
#[test]
fn control_listed_writer_is_denied() {
    assert_denied(r#"cp /tmp/e "$HOME/.harness/remote/trusted-keys""#);
}
