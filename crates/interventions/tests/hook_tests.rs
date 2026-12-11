//! Spec: docs/specs/interventions.md — hooks, record, storage.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::{bin, records, run};
use serde_json::{json, Value};
use std::io::Write;
use std::process::Stdio;

fn bash_payload(cmd: &str) -> String {
    json!({"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":cmd},
           "tool_response":{"stdout":"","stderr":""},"session_id":"sess-1","cwd":"/tmp/projx"})
    .to_string()
}

fn assert_quiet_ok(o: &std::process::Output) {
    assert_eq!(o.status.code(), Some(0), "hook must exit 0");
    assert!(o.stdout.is_empty(), "hook stdout must be empty");
}

fn bash_records(cmd: &str) -> Vec<Value> {
    let d = tempfile::tempdir().unwrap();
    let o = run(
        d.path(),
        &["hook", "post-tool-use"],
        Some(&bash_payload(cmd)),
    );
    assert_quiet_ok(&o);
    records(d.path())
}

fn kinds(rs: &[Value]) -> Vec<String> {
    let mut k: Vec<String> = rs
        .iter()
        .map(|r| r["kind"].as_str().unwrap_or("?").to_string())
        .collect();
    k.sort();
    k
}

fn ask_payload(response: Value) -> String {
    json!({"hook_event_name":"PostToolUse","tool_name":"AskUserQuestion",
        "tool_input":{"questions":[{"question":"Which one?"}]},
        "tool_response":response,
        "session_id":"sess-1","cwd":"/tmp/projx"})
    .to_string()
}

#[test]
fn h3_ask_user_question_recorded_with_answers() {
    let d = tempfile::tempdir().unwrap();
    let p = ask_payload(json!({"answers":{"Which one?":"A"}}));
    let o = run(d.path(), &["hook", "post-tool-use"], Some(&p));
    assert_quiet_ok(&o);
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0]["kind"], "H3");
    assert_eq!(rs[0]["parse"], "ok");
    assert_eq!(rs[0]["source"], "hook:AskUserQuestion");
    assert_eq!(rs[0]["session"], "sess-1");
    assert_eq!(rs[0]["detail"]["answers"]["Which one?"], "A");
}

#[test]
fn h3_without_answers_is_undetermined_with_raw() {
    let d = tempfile::tempdir().unwrap();
    let p = ask_payload(json!({}));
    let o = run(d.path(), &["hook", "post-tool-use"], Some(&p));
    assert_quiet_ok(&o);
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "record must not be dropped: {rs:?}");
    assert_eq!(rs[0]["kind"], "H3");
    assert_eq!(rs[0]["parse"], "undetermined");
    assert!(rs[0]["detail"]["raw"].is_string(), "{:?}", rs[0]);
}

#[test]
fn h3_answers_wrong_shape_is_undetermined_with_raw() {
    let d = tempfile::tempdir().unwrap();
    let p = ask_payload(json!({"answers":"not-an-object"}));
    let o = run(d.path(), &["hook", "post-tool-use"], Some(&p));
    assert_quiet_ok(&o);
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0]["kind"], "H3");
    assert_eq!(rs[0]["parse"], "undetermined");
    assert!(rs[0]["detail"]["raw"].is_string());
}

#[test]
fn h4_reviewgate_skip() {
    let rs = bash_records("reviewgate skip --reason x");
    assert_eq!(kinds(&rs), vec!["H4"], "{rs:?}");
    assert_eq!(rs[0]["detail"]["command"], "reviewgate skip --reason x");
    assert!(rs[0]["detail"]["match"].is_string());
    assert_eq!(rs[0]["source"], "hook:Bash");
}

#[test]
fn h4_git_commit_no_verify() {
    let rs = bash_records("git commit --no-verify -m wip");
    assert_eq!(kinds(&rs), vec!["H4"], "{rs:?}");
    assert_eq!(rs[0]["detail"]["match"], "--no-verify");
}

#[test]
fn h5_git_push_origin_main() {
    let rs = bash_records("git push origin main");
    assert_eq!(kinds(&rs), vec!["H5"], "{rs:?}");
    assert_eq!(rs[0]["detail"]["command"], "git push origin main");
}

#[test]
fn h5_git_merge() {
    let rs = bash_records("git merge foo");
    assert_eq!(kinds(&rs), vec!["H5"], "{rs:?}");
}

#[test]
fn h5_rollout_plugins_script() {
    let rs = bash_records("scripts/rollout-plugins.sh");
    assert_eq!(kinds(&rs), vec!["H5"], "{rs:?}");
}

#[test]
fn push_no_verify_records_both_h4_and_h5() {
    let rs = bash_records("git push --no-verify");
    assert_eq!(kinds(&rs), vec!["H4", "H5"], "{rs:?}");
}

#[test]
fn unrelated_bash_records_nothing() {
    let rs = bash_records("ls -la");
    assert!(rs.is_empty(), "{rs:?}");
}

#[test]
fn user_prompt_submit_records_u() {
    let d = tempfile::tempdir().unwrap();
    let p = json!({"hook_event_name":"UserPromptSubmit","prompt":"do the thing",
        "session_id":"sess-2","cwd":"/tmp/projx"})
    .to_string();
    let o = run(d.path(), &["hook", "user-prompt-submit"], Some(&p));
    assert_quiet_ok(&o);
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0]["kind"], "U");
    assert_eq!(rs[0]["parse"], "ok");
    assert_eq!(rs[0]["source"], "hook:user-prompt-submit");
    assert_eq!(rs[0]["detail"]["prompt"], "do the thing");
}

#[test]
fn non_json_stdin_is_u_undetermined_exit0() {
    let d = tempfile::tempdir().unwrap();
    let o = run(
        d.path(),
        &["hook", "user-prompt-submit"],
        Some("this is not json {"),
    );
    assert_quiet_ok(&o);
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0]["kind"], "U");
    assert_eq!(rs[0]["parse"], "undetermined");
    assert_eq!(rs[0]["source"], "hook:user-prompt-submit");
}

#[test]
fn records_have_all_required_fields() {
    let d = tempfile::tempdir().unwrap();
    let o = run(
        d.path(),
        &["hook", "post-tool-use"],
        Some(&bash_payload("git merge foo")),
    );
    assert_quiet_ok(&o);
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "{rs:?}");
    let r = &rs[0];
    assert_eq!(r["v"], 1);
    for k in ["ts", "kind", "source", "project", "session", "parse"] {
        assert!(r[k].is_string(), "field {k} missing/non-string in {r}");
    }
    assert!(r["ts"].as_str().unwrap().ends_with('Z'));
    assert!(r["project"].as_str().unwrap().contains("projx"), "{r}");
    assert_eq!(r["session"], "sess-1");
}

#[test]
fn record_manual_h1_is_stored() {
    let d = tempfile::tempdir().unwrap();
    let o = run(
        d.path(),
        &["record", "--kind", "H1", "--note", "go left"],
        None,
    );
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let rs = records(d.path());
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0]["kind"], "H1");
    assert_eq!(rs[0]["detail"]["note"], "go left");
}

#[test]
fn record_invalid_kind_h9_exits_nonzero_and_stores_nothing() {
    let d = tempfile::tempdir().unwrap();
    let o = run(d.path(), &["record", "--kind", "H9", "--note", "x"], None);
    let c = o.status.code();
    assert!(
        c.is_some() && c != Some(0) && c != Some(99),
        "H9 must be rejected by the program (not the stub), got {c:?}"
    );
    assert!(records(d.path()).is_empty());
}

#[test]
fn sandbox_home_writes_under_home_dot_interventions_log() {
    let home = tempfile::tempdir().unwrap();
    let mut cmd = bin();
    cmd.args(["hook", "user-prompt-submit"])
        .env_remove("INTERVENTIONS_DIR")
        .env("HARNESS_SANDBOX_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    {
        let mut si = child.stdin.take().unwrap();
        let p = json!({"prompt":"hi","session_id":"s","cwd":"/tmp/projx"}).to_string();
        si.write_all(p.as_bytes()).unwrap();
    }
    let o = child.wait_with_output().unwrap();
    assert_quiet_ok(&o);
    let rs = records(&home.path().join(".interventions"));
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0]["kind"], "U");
}
