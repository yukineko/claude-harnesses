// Shared fixture for the fde-forget2 contract tests (spec fde-forget2).
// Integration-test helper: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Builds on `deliver_support::Fx`: the ledger is written DIRECTLY and
//! `fde evidence red|green|pass` is never called (it nests sandbox-exec). The
//! acceptance goes through the real `fde ask-record` hook with a transcript.
//!
//! A test file declares `mod common; mod deliver_support; mod forget2_support;`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::common::{
    code, fde_bin, pretooluse_payload, run_fde, run_gate, show, snapshot_files, stderr, stdout,
    TempPlace,
};
use crate::deliver_support::{green, Fx, ACCEPT, DONE, PENDING};

pub const DELETE: &str = "削除する";

/// stdout and stderr of a hook / command, for message assertions.
pub fn text(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
}

/// The gate's verdict on a Bash command from `cwd`.
pub fn bash(fx: &Fx, cwd: &Path, cmd: &str) -> Output {
    let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
    run_gate(cwd, &fx.state, payload.as_bytes())
}

pub fn assert_allowed(out: &Output, what: &str) {
    assert_eq!(code(out), Some(0), "{what}: gate must allow: {}", show(out));
}

/// Denied (exit 2) and the message names the Ask route.
pub fn assert_denied(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: gate must deny: {}", show(out));
    let t = text(out);
    assert!(
        t.contains("fde forget --by-ask") && t.contains(DELETE),
        "{what}: the deny message must name the Ask route (`fde forget --by-ask`, `{DELETE}`): {t}"
    );
}

/// Denied (exit 2); no message requirement (compound forms etc.).
pub fn assert_denied_plain(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: gate must deny: {}", show(out));
}

/// Delegated target, ledger complete (RED then GREEN of every requirement),
/// `target.toml` present, and DELIVERED: `fde deliver` wrote the three
/// documents and the review entry is recorded (fde-delegate-all R7: this, not
/// a final confirmation, is what lets the model run `fde forget`).
pub fn done() -> Fx {
    let fx = pending();
    deliver_it(&fx);
    fx.assert_report(0, "fixture: delivered");
    fx
}

/// Run `fde deliver` into a temp dir that lives for the rest of the process
/// (the documents must stay where deliver put them) and assert it succeeded.
pub fn deliver_it(fx: &Fx) {
    let od = crate::deliver_support::out_dir();
    let o = fx.deliver(&od.path);
    crate::deliver_support::assert_ok_three(&o, &od.path);
    Box::leak(Box::new(od));
}

/// Delegated target, ledger complete, `target.toml` present, NOT delivered
/// yet (report exits 0 with the review line, but no document exists).
pub fn pending() -> Fx {
    let fx = Fx::delegated(&crate::deliver_support::std_spec());
    fx.complete();
    fs::write(
        fx.target_dir().join("target.toml"),
        "ratify = \"delegated-reversible\"\n",
    )
    .unwrap();
    fx
}

pub fn registration_exists(fx: &Fx) -> bool {
    fx.target_dir().join("registration.json").is_file()
}

pub fn accept_path(fx: &Fx) -> PathBuf {
    fx.target_dir().join("accept-answer.json")
}

pub fn sha_file(p: &Path) -> String {
    let mut h = Sha256::new();
    h.update(fs::read(p).unwrap());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn edit_json(p: &Path, f: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_slice(&fs::read(p).unwrap()).unwrap();
    f(&mut v);
    fs::write(p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}

/// Point `registered_from` of the registration at `proj` (the registering
/// project). Must be done BEFORE the final confirmation is recorded (the
/// answer binds the registration file's digest).
pub fn set_registered_from(fx: &Fx, proj: &Path) {
    let p = proj.canonicalize().unwrap();
    edit_json(&fx.target_dir().join("registration.json"), |v| {
        v["registered_from"] = json!(p.to_str().unwrap());
    });
}

pub fn remove_registered_from(fx: &Fx) {
    edit_json(&fx.target_dir().join("registration.json"), |v| {
        v.as_object_mut().unwrap().remove("registered_from");
    });
}

fn run_ask_record(cwd: &Path, state: &Path, payload: &Value) {
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("ask-record")
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    let mut child = c.spawn().expect("spawn ask-record");
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes());
    let out = child.wait_with_output().unwrap();
    assert_eq!(code(&out), Some(0), "ask-record: {}", show(&out));
}

/// A human answer to the final-confirmation question with `label` (the
/// accepting label is `同意する`). The transcript proves the model's own call
/// carried no answers.
pub fn answer(fx: &Fx, label: &str, tool_id: &str) {
    let q = format!(
        "最終確認: この成果を受け入れますか? [fde-accept:{}:{}]",
        fx.key,
        fx.spec_fp()
    );
    let qs = json!([{"question": q, "header": "最終確認",
        "options": [{"label": ACCEPT, "description": "d"}, {"label": "却下", "description": "d"}],
        "multiSelect": false}]);
    let place = TempPlace::new("fde-f2-ans-");
    let tpath = place.path.join("transcript.jsonl");
    let line = json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":tool_id,"name":"AskUserQuestion","input":{"questions": qs.clone()}}]}});
    fs::write(&tpath, format!("{line}\n")).unwrap();
    let payload = json!({
        "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
        "transcript_path": tpath, "tool_use_id": tool_id,
        "tool_input": {"questions": qs.clone()},
        "tool_response": {"questions": qs, "answers": {q: label}, "annotations": {}}
    });
    run_ask_record(&fx.root, &fx.state, &payload);
}

/// The human's `削除する` approval of forgetting this registration.
pub fn approve_forget(fx: &Fx, cwd: &Path) {
    let q = format!("この登録を削除しますか? [fde-forget {}]", fx.key);
    let qs = json!([{"question": q, "header": "削除",
        "options": [{"label": DELETE, "description": "d"}, {"label": "削除しない", "description": "d"}],
        "multiSelect": false}]);
    let place = TempPlace::new("fde-f2-del-");
    let tpath = place.path.join("transcript.jsonl");
    let line = json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_F2_FORGET","name":"AskUserQuestion","input":{"questions": qs.clone()}}]}});
    fs::write(&tpath, format!("{line}\n")).unwrap();
    let payload = json!({
        "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
        "transcript_path": tpath, "tool_use_id": "toolu_F2_FORGET",
        "tool_input": {"questions": qs.clone()},
        "tool_response": {"questions": qs, "answers": {q: DELETE}, "annotations": {}}
    });
    run_ask_record(cwd, &fx.state, &payload);
}

/// The Ask route: record `削除する`, then `fde forget --by-ask [TARGET]`;
/// exit 0 and the registration is gone.
pub fn ask_route_removes(fx: &Fx, cwd: &Path, target: Option<&str>) {
    approve_forget(fx, cwd);
    let mut args = vec!["forget", "--by-ask"];
    if let Some(t) = target {
        args.push(t);
    }
    let out = run_fde(cwd, &fx.state, &args);
    assert_eq!(code(&out), Some(0), "ask route: {}", show(&out));
    assert!(
        !registration_exists(fx),
        "ask route must remove registration.json"
    );
}

/// Whether `fde report` ends the target with the post-review line (exit 0).
/// Re-anchored (R7/R10): this is the new "complete" line, NOT a forget gate.
pub fn report_says_done(fx: &Fx) -> bool {
    let r = fx.report();
    code(&r) == Some(0) && stdout(&r).contains(DONE)
}

/// Whether `fde report` still prints the retired `最終確認: 待ち` /
/// `最終確認: 済` lines (it must not, R7).
pub fn report_prints_retired_line(fx: &Fx) -> bool {
    let r = fx.report();
    stdout(&r).contains(PENDING) || stdout(&r).contains(crate::deliver_support::OLD_DONE)
}

/// Byte snapshot of the whole per-target state directory.
pub fn target_snapshot(fx: &Fx) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    snapshot_files(&fx.target_dir())
}

/// Append a record to the ledger (a change after the answer).
pub fn append_ledger_record(fx: &Fx) {
    fx.append(&[green("R1", "cargo test -p fde --test t_R1")]);
}
