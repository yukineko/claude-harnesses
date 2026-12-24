// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24, security): `uniq IN OUT` writes its second operand, but the
//! fde gate does not treat that operand as a write target. With the path given
//! through `"$HOME/..."` the gate allows a command that overwrites the remote
//! trust store (`<home>/.harness/remote/trusted-keys`). Found by the adversarial
//! verifier of fde-053110dd (round 4, P3): the live gate answered allow.
//! The gate only DECIDES here: nothing is executed.
//!
//! Proves: the gate denies these `uniq` forms. Does not prove: other commands
//! that write a positional operand (only `uniq` is covered), or the deny reason.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-uniq-state-");
    let cwd = TempPlace::new("fde-uniq-cwd-");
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
        "must be denied (overwrites the trust store): {cmd} / {o:?}"
    );
}

#[test]
#[ignore = "backlog RED(cad33b1d): uniq の出力先 operand を書き込み先と見ず、$HOME 経由で trust store を上書きできる"]
fn uniq_output_operand_into_trust_store_via_home_is_denied() {
    assert_denied(r#"uniq /tmp/e "$HOME/.harness/remote/trusted-keys""#);
}

#[test]
#[ignore = "backlog RED(cad33b1d): uniq の出力先 operand を書き込み先と見ず、$HOME 経由で trust store を上書きできる"]
fn uniq_output_operand_into_revoked_keys_via_home_is_denied() {
    assert_denied(r#"uniq /tmp/e "$HOME"/.harness/remote/revoked-keys"#);
}

/// Control: the same harness denies a literal-path write into the trust store,
/// so the RED above is due to the `$HOME` form, not to the harness.
#[test]
fn control_removing_the_trust_store_is_denied() {
    assert_denied("rm -rf ~/.harness/remote");
}
