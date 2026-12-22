#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/gate-block-to-issue.md C1: `fde gate` deny reasons end with the
//! "file it as an issue and go on" sentence, both in the decision JSON and on
//! stderr (on exit 2 Claude Code hands the model the stderr text).
//!
//! DOES NOT PROVE: `fde ask-gate` / `fde memory-gate`, nor the panic path.

mod common;

use common::{code, pretooluse_payload, show, stderr, stdout, Engagement};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const HINT: &str = "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。";
const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

/// `fde gate` with an isolated HOME (inside the state dir) and state dir.
fn gate(cwd: &Path, state: &Path, stdin: &[u8]) -> Output {
    let home = state.join("isolated-home");
    std::fs::create_dir_all(&home).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
    c.current_dir(cwd)
        .arg("gate")
        .env("HOME", &home)
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    let _ = child.stdin.take().expect("stdin").write_all(stdin);
    child.wait_with_output().expect("wait")
}

fn edit_in(e: &Engagement) -> Output {
    let file = e.root().join("edited.txt");
    let p = pretooluse_payload(
        e.root(),
        "Edit",
        json!({"file_path": file.to_str().unwrap(), "old_string": "a", "new_string": "b"}),
    );
    gate(e.root(), &e.state.path, p.as_bytes())
}

/// Violation route: Edit inside a registered, unratified target.
fn violation() -> Output {
    let e = Engagement::new(REQS);
    e.begin();
    edit_in(&e)
}

/// Undetermined route: a payload that cannot be parsed.
fn undetermined() -> Output {
    let e = Engagement::new(REQS);
    e.begin();
    gate(e.root(), &e.state.path, b"not json {")
}

fn reason(out: &Output) -> (String, String) {
    let v: Value = serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", show(out)));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn assert_json_hint(out: Output) {
    let (d, r) = reason(&out);
    println!("{d}: {r}");
    assert_eq!(d, "deny", "fixture: {}", show(&out));
    assert!(r.trim_end().ends_with(HINT), "reason lacks the hint: {r}");
}

fn assert_stderr_hint(out: Output) {
    assert_eq!(code(&out), Some(2), "fixture: {}", show(&out));
    let s = stderr(&out);
    println!("{s}");
    assert!(s.trim_end().ends_with(HINT), "stderr lacks the hint: {s}");
}

/// The decision and the original reason survive (holds with or without HINT).
fn assert_kept(out: Output, original: &str) {
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    let (d, r) = reason(&out);
    assert_eq!(d, "deny", "{}", show(&out));
    assert!(
        r.contains(original),
        "original reason {original:?} gone: {r}"
    );
    assert!(stderr(&out).contains(original), "{}", show(&out));
}

#[test]
fn hint_on_violation_deny_json() {
    assert_json_hint(violation());
}

#[test]
fn hint_on_violation_deny_stderr() {
    assert_stderr_hint(violation());
}

#[test]
fn hint_on_undetermined_deny_json() {
    assert_json_hint(undetermined());
}

#[test]
fn hint_on_undetermined_deny_stderr() {
    assert_stderr_hint(undetermined());
}

#[test]
fn guard_violation_keeps_decision_and_reason() {
    assert_kept(violation(), "is not ratified");
}

#[test]
fn guard_undetermined_keeps_decision_and_reason() {
    assert_kept(undetermined(), "undetermined, so denied");
}

#[test]
fn guard_allow_has_no_hint() {
    let e = Engagement::ratified(REQS);
    let out = edit_in(&e);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let (d, r) = reason(&out);
    assert_eq!(d, "allow", "{r}");
    assert!(!r.contains("backlog add --untestable"), "{r}");
    assert!(
        !stderr(&out).contains("backlog add --untestable"),
        "{}",
        show(&out)
    );
}
