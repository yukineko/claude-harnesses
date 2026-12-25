// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 146dadd3 (security): `cargo`, `npm` and `python3` are in
//! `NOPATH_COMMANDS`, so under an unknown cwd (`cd $X && ...`) their words are
//! not taken as write paths. `cargo build --target-dir d`,
//! `python3 -m venv d` and `npm --prefix d install` write to the path an operand
//! names, so a relative `d` can land inside an unratified target. The gate only
//! DECIDES here: nothing is executed.
//!
//! Proves: the gate's decision for exactly the command strings below, with an
//! unratified engagement and an unknown cwd (the control `cp` is denied first).
//!
//! Does not prove: that these commands actually write at run time; other
//! output-naming options or tools (`cargo --out-dir`, `cargo new d`,
//! `cargo install --root d`, `python3 -m zipfile`, `pip --target`, `npx`,
//! `yarn`); absolute paths; a known cwd; or that the deny comes from the `d`
//! word rather than another operand.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `cmd` while an unratified target is registered. The
/// hook cwd is an empty directory outside the target: from inside it every Bash
/// call is denied, whatever the command.
fn decision(e: &Engagement, cmd: &str) -> Option<String> {
    let cwd = e.spec_dir.path.canonicalize().unwrap();
    let p = pretooluse_payload(&cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(&cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .map(str::to_string)
}

/// An unratified engagement whose fixture is shown to deny the listed writer
/// `cp` under an unknown cwd, so a verdict on another command is not vacuous.
fn engagement() -> Engagement {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let control = "cd $X && cp /dev/null f";
    assert_eq!(
        decision(&e, control).as_deref(),
        Some("deny"),
        "control: {control}"
    );
    e
}

fn assert_denied(cmd: &str) {
    let e = engagement();
    assert_eq!(
        decision(&e, cmd).as_deref(),
        Some("deny"),
        "must be denied: {cmd}"
    );
}

fn assert_allowed(cmd: &str) {
    let e = engagement();
    assert_eq!(
        decision(&e, cmd).as_deref(),
        Some("allow"),
        "must stay allowed: {cmd}"
    );
}

/// Proves: `cargo build --target-dir d` is denied under an unknown cwd. Does not
/// prove: other cargo subcommands with `--target-dir`.
#[test]
#[ignore = "backlog 146dadd3: RED until fixed"]
fn cargo_target_dir_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && cargo build --target-dir d");
}

/// Proves: the attached spelling `--target-dir=d` is denied under an unknown
/// cwd. Does not prove: `CARGO_TARGET_DIR=d` or `--config build.target-dir`.
#[test]
#[ignore = "backlog 146dadd3: RED until fixed"]
fn cargo_target_dir_attached_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && cargo build --target-dir=d");
}

/// Proves: `python3 -m venv d` is denied under an unknown cwd. Does not prove:
/// other `-m` modules that write, or `python`.
#[test]
#[ignore = "backlog 146dadd3: RED until fixed"]
fn python_venv_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && python3 -m venv d");
}

/// Proves: `npm --prefix d install` is denied under an unknown cwd. Does not
/// prove: other npm subcommands with `--prefix`.
#[test]
#[ignore = "backlog 146dadd3: RED until fixed"]
fn npm_prefix_before_install_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && npm --prefix d install");
}

/// Proves: `npm install --prefix d` is denied under an unknown cwd. Does not
/// prove: the attached spelling `--prefix=d`.
#[test]
#[ignore = "backlog 146dadd3: RED until fixed"]
fn npm_prefix_after_install_under_unknown_cwd_is_denied() {
    assert_denied("cd $X && npm install --prefix d");
}

/// Regression guard. Proves: `cargo test -p fde` stays allowed under an unknown
/// cwd. Does not prove: other options of `cargo test`.
#[test]
fn cargo_test_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && cargo test -p fde");
}

/// Regression guard. Proves: bare `cargo build` stays allowed under an unknown
/// cwd. Does not prove: that it writes nothing (it writes its default target
/// directory).
#[test]
fn cargo_build_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && cargo build");
}

/// Regression guard. Proves: `python3 script.py` stays allowed under an unknown
/// cwd. Does not prove: what the script writes.
#[test]
fn python_script_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && python3 script.py");
}

/// Regression guard. Proves: `npm test` stays allowed under an unknown cwd.
/// Does not prove: what the test script writes.
#[test]
fn npm_test_under_unknown_cwd_is_allowed() {
    assert_allowed("cd $X && npm test");
}
