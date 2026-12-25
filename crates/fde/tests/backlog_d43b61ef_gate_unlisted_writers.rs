// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog d43b61ef (RED, security): `bashwords::WRITERS` is a deny list, so a
//! command not on it is judged read-only. `shuf -o FILE`, `mktemp TEMPLATE` and
//! `fallocate FILE` write their argument. The path is given as `$P<name>/...`
//! from the target's parent: with `P` unset the shell writes into the
//! unratified target, and the gate allows it.
//! The gate only DECIDES here: nothing is executed.
//!
//! Proves: the gate denies these three forms. Does not prove: other unlisted
//! commands. A literal target path is already denied for any command.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `make(<target dir name>)` run from the target's parent.
fn decision(make: impl Fn(&str) -> String) -> (Option<String>, String) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let root = e.root().canonicalize().unwrap();
    let cwd = root.parent().unwrap();
    let cmd = make(&root.file_name().unwrap().to_string_lossy());
    let p = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"].as_str();
    (d.map(str::to_string), cmd)
}

fn assert_denied(make: impl Fn(&str) -> String) {
    // Control: the listed writer `cp` in the same position is denied.
    let (control, cmd) = decision(|name| format!("cp /dev/null $P{name}/f"));
    assert_eq!(control.as_deref(), Some("deny"), "control: {cmd}");
    let (got, cmd) = decision(make);
    assert_eq!(
        got.as_deref(),
        Some("deny"),
        "writes into the target: {cmd}"
    );
}

#[test]
#[ignore = "backlog d43b61ef: RED until fixed"]
fn shuf_output_into_unratified_target_is_denied() {
    assert_denied(|name| format!("shuf -e x -o $P{name}/f"));
}

#[test]
#[ignore = "backlog d43b61ef: RED until fixed"]
fn mktemp_into_unratified_target_is_denied() {
    assert_denied(|name| format!("mktemp $P{name}/fXXXXXX"));
}

#[test]
#[ignore = "backlog d43b61ef: RED until fixed"]
fn fallocate_into_unratified_target_is_denied() {
    assert_denied(|name| format!("fallocate -l 1 $P{name}/f"));
}
