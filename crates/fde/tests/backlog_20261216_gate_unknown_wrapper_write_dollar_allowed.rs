// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (tag fail-open): `crates/fde/src/bashwords.rs` treats every command not in
//! `WRITERS` (and not a known WRAPPER / keyword) as read-only. So an unknown wrapper
//! (`wrapper-x`) followed by a write-capable command with an unresolvable `$` word
//! (`wrapper-x rm $x`) is classified read-only and ALLOWED while the target is unratified.
//! The fde-gate-fp spec R5 said such a command must stay denied (an unknown command
//! may be a wrapper of a writer); the guard was dropped at implementation time.
//! Control: the same `rm $x` without the wrapper is not allowed (fail-closed holds there).
//! Asserts only "not allow" (Deny or Ask are both acceptable resolutions).
//! Run: `cargo test -p fde --test backlog_20261216_gate_unknown_wrapper_write_dollar_allowed -- --ignored`.
//!
//! Does not prove: which unknown commands deserve restriction in general (a wrapper
//! allowlist vs. a deny of unknown-command + `$`), only that this shape is not allowed.

mod common;

use std::path::Path;
use std::process::Output;

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate(e: &Engagement, cwd: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    run_gate(cwd, &e.state.path, p.as_bytes())
}

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    assert_eq!(code(&e.fde(&["status"])), Some(1), "fixture: unratified");
    e
}

#[test]
#[ignore = "RED(b2216560): unknown wrapper + write command + `$` word is classified read-only and allowed"]
fn unknown_wrapper_with_rm_dollar_is_not_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-unkwrap-cwd-");
    let mut failures = Vec::new();
    for cmd in [
        r#"wrapper-x rm $x"#,
        r#"wrapper-x rm -rf $x"#,
        r#"wrapper-x cp a $x"#,
        r#"wrapper-x mv a $x"#,
    ] {
        let out = gate(&e, &cwd.path, cmd);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{cmd}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "must not be allowed:\n{}",
        failures.join("\n")
    );
}

/// Control: without the unknown wrapper, `rm $x` is not allowed (passes today).
#[test]
fn control_plain_rm_dollar_is_not_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-unkwrap-cwd-");
    let out = gate(&e, &cwd.path, r#"rm $x"#);
    assert_ne!(decision(&out).as_deref(), Some("allow"), "{}", show(&out));
}
