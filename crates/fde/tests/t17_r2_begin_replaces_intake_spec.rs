// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t17 R2: `fde begin --spec NEW` on an intake'd target that is still
//! unratified and has zero evidence replaces the registered spec (exit 0),
//! keeping the intake link and the owner. Ratified targets, targets with
//! evidence, a different session, or an undeterminable ledger/link keep the
//! old behaviour (exit 1 / exit 2) with the state dir byte-identical.
//!
//! Written by an independent test author (CLAUDE.md 2(a)); the implementer
//! must match this contract, not edit these tests to pass. Spec: fde-t17 R2
//! acceptance 1-8 (assumption A1: "zero evidence" = evidence.json absent or
//! zero records, counting records of any past fingerprint/epoch).

mod common;
mod stage3_p8_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{
    code, fde_bin, parse_resolved, pretooluse_payload, run_gate, show, snapshot_files, stderr,
    stdout, write_spec, Engagement, SESSION_ID_VAR, TEST_SESSION_ID,
};
use stage3_p8_support::{run, typed_engagement, Stub, TASK};

struct Fx {
    e: Engagement,
    s: Stub,
    /// The NEW spec (a different spec id, same requirement).
    new_spec: PathBuf,
}

/// An intake'd, unratified, evidence-free target registered with the OLD spec.
fn intaken() -> Fx {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    // fde-t9: `intake done` refuses a claim recorded without `tags`.
    s.with_empty_tags();
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(code(&out), Some(0), "fixture intake: {}", show(&out));
    let new_spec = write_spec(&e.spec_dir.path, "new.toml", "t17-new", &[("R1", "first")]);
    Fx { e, s, new_spec }
}

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn read_json(p: &Path) -> serde_json::Value {
    let b = fs::read(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    serde_json::from_slice(&b).unwrap_or_else(|e| panic!("parse {}: {e}", p.display()))
}

/// `fde begin --spec NEW` as session `session` (stub backlog on PATH).
fn begin_as(fx: &Fx, session: &str) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(fx.e.root())
        .args(["begin", "--spec"])
        .arg(&fx.new_spec)
        .env("FDE_STATE_DIR", &fx.e.state.path)
        .env("HOME", fx.s.home.path())
        .env("PATH", format!("{}:/usr/bin:/bin", fx.s.dir.display()))
        .env(SESSION_ID_VAR, session);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.output().expect("spawn fde")
}

fn begin_new(fx: &Fx) -> Output {
    begin_as(fx, TEST_SESSION_ID)
}

fn assert_refused_unchanged(
    fx: &Fx,
    out: &Output,
    want: i32,
    before: &std::collections::BTreeMap<PathBuf, Vec<u8>>,
    what: &str,
) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    assert_eq!(
        &snapshot_files(&fx.e.state.path),
        before,
        "{what}: the state dir must be byte-identical"
    );
}

#[test]
fn begin_new_spec_replaces_the_registered_spec() {
    let fx = intaken();
    let out = begin_new(&fx);
    assert_eq!(code(&out), Some(0), "replace must succeed: {}", show(&out));
    let reg = read_json(&target_dir(&fx.e).join("registration.json"));
    assert_eq!(
        reg["spec"].as_str().unwrap(),
        fx.new_spec.canonicalize().unwrap().to_str().unwrap(),
        "registration.json must name the NEW spec's canonical path"
    );
}

#[test]
fn replacement_keeps_intake_link_and_owner_and_intake_done_still_works() {
    let fx = intaken();
    let dir = target_dir(&fx.e);
    let link_before = read_json(&dir.join("intake.json"));
    let owner_before = read_json(&dir.join("owner.json"));

    let out = begin_new(&fx);
    assert_eq!(code(&out), Some(0), "replace: {}", show(&out));

    let link_after = read_json(&dir.join("intake.json"));
    for k in ["task", "hashkey", "session"] {
        assert_eq!(link_after[k], link_before[k], "intake.json `{k}` unchanged");
    }
    assert_eq!(
        read_json(&dir.join("owner.json"))["owner"],
        owner_before["owner"],
        "owner.json's session must not change on a same-session replacement"
    );

    // The engagement continues on the NEW spec and `intake done` closes it.
    let spec = fx.new_spec.to_str().unwrap();
    let r = fx.e.fde(&["ratify", "--spec", spec]);
    assert_eq!(code(&r), Some(0), "ratify NEW: {}", show(&r));
    let flag = fx.e.spec_dir.path.join("t17-flag");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = fx.e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED: {}", show(&red));
    fs::write(&flag, "").unwrap();
    let green =
        fx.e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&green), Some(0), "GREEN: {}", show(&green));
    let done = run(
        &fx.s,
        true,
        fx.e.root(),
        &fx.e.state.path,
        &["intake", "done"],
    );
    assert_eq!(code(&done), Some(0), "intake done: {}", show(&done));
    assert_eq!(fx.s.calls_of("done").len(), 1, "backlog done called once");
}

#[test]
fn status_after_replacement_is_registered_and_unratified_for_the_new_spec() {
    let fx = intaken();
    let out = begin_new(&fx);
    assert_eq!(code(&out), Some(0), "replace: {}", show(&out));
    let st = fx.e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "unratified status exits 1: {}",
        show(&st)
    );
    let err = stderr(&st);
    assert!(
        err.contains("registered with spec") && err.contains("not ratified"),
        "status must report registered-but-unratified: {err}"
    );
    assert!(
        err.contains(fx.new_spec.canonicalize().unwrap().to_str().unwrap()),
        "status must name the NEW spec: {err}"
    );
}

#[test]
fn ratified_target_is_not_replaced() {
    let fx = intaken();
    fx.e.ratify();
    let before = snapshot_files(&fx.e.state.path);
    let out = begin_new(&fx);
    assert_refused_unchanged(&fx, &out, 1, &before, "ratified target");
}

#[test]
fn target_with_evidence_is_not_replaced() {
    let fx = intaken();
    // Evidence can only be recorded against a ratified spec, so: ratify,
    // record one RED, then drop ratification.json. That leaves the
    // unratified-with-evidence state (an earlier epoch's record still counts).
    fx.e.ratify();
    let flag = fx.e.spec_dir.path.join("t17-ev-flag");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = fx.e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(
        code(&red),
        Some(0),
        "fixture: record one RED: {}",
        show(&red)
    );
    let recs = read_json(&target_dir(&fx.e).join("evidence.json"));
    assert!(
        recs["records"].as_array().is_some_and(|a| !a.is_empty()),
        "fixture: the ledger must hold a record on an unratified target: {recs}"
    );
    fs::remove_file(target_dir(&fx.e).join("ratification.json")).unwrap();
    let st = fx.e.fde(&["status"]);
    assert!(
        stderr(&st).contains("not ratified"),
        "fixture: target must be unratified again: {}",
        show(&st)
    );
    let before = snapshot_files(&fx.e.state.path);
    let out = begin_new(&fx);
    assert_refused_unchanged(&fx, &out, 1, &before, "target with evidence");
}

#[test]
fn unparseable_evidence_ledger_is_undeterminable_exit_2() {
    let fx = intaken();
    fs::write(target_dir(&fx.e).join("evidence.json"), b"{ not json").unwrap();
    let before = snapshot_files(&fx.e.state.path);
    let out = begin_new(&fx);
    assert_refused_unchanged(&fx, &out, 2, &before, "corrupt evidence.json");
}

#[test]
fn other_session_cannot_replace() {
    let fx = intaken();
    let before = snapshot_files(&fx.e.state.path);
    let out = begin_as(&fx, "some-other-session");
    assert_refused_unchanged(&fx, &out, 1, &before, "other session");
}

#[test]
fn unreadable_intake_session_is_undeterminable_exit_2() {
    let fx = intaken();
    fs::write(target_dir(&fx.e).join("intake.json"), b"{ not json").unwrap();
    let before = snapshot_files(&fx.e.state.path);
    let out = begin_new(&fx);
    assert_refused_unchanged(&fx, &out, 2, &before, "corrupt intake.json");
}

/// Regression guard (spec R2 acceptance 8; passes today, RED comes from the
/// tests above): the gate allows a lone `fde begin --spec <SPEC> <TARGET>`
/// while the target is registered and unratified.
#[test]
fn gate_allows_a_lone_begin_while_unratified() {
    let fx = intaken();
    let cmd = format!(
        "fde begin --spec {} {}",
        fx.new_spec.to_str().unwrap(),
        fx.e.root().to_str().unwrap()
    );
    let payload = pretooluse_payload(fx.e.root(), "Bash", serde_json::json!({ "command": cmd }));
    let out = run_gate(fx.e.root(), &fx.e.state.path, payload.as_bytes());
    let v: serde_json::Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|e| panic!("gate stdout must be JSON ({e}): {}", show(&out)));
    assert_eq!(
        v["hookSpecificOutput"]["permissionDecision"],
        "allow",
        "must allow: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0));
}
