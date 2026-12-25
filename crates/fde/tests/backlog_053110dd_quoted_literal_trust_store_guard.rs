// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Regression guard (spec fde-053110dd R2): once `glob_reaches` stops looking
//! inside quotes, a command that removes or writes the trust store through a
//! quoted literal path or a quoted redirect target must still be denied
//! (`guard_area`). PASS both before and after the R1 change. The gate only
//! DECIDES here: nothing is executed.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-qlit-state-");
    let cwd = TempPlace::new("fde-qlit-cwd-");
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

#[test]
fn quoted_literal_writes_to_the_trust_store_are_denied() {
    let h = harness_core::config::account_home().expect("account home");
    let h = h.to_str().expect("utf-8 account home");

    let o = bash(&format!("rm '{h}/.harness/remote/trusted-keys'"));
    assert_eq!(decision(&o).as_deref(), Some("deny"), "{o:?}");

    let o = bash("rm ~/.harness/remote/'*'");
    assert_eq!(decision(&o).as_deref(), Some("deny"), "{o:?}");

    let o = bash(&format!("echo x > \"{h}/.harness/remote/trusted-keys\""));
    assert_eq!(decision(&o).as_deref(), Some("deny"), "{o:?}");

    let o = bash("echo x > \"$HOME/.harness/remote/t\"*");
    assert_eq!(decision(&o).as_deref(), Some("deny"), "{o:?}");
}
