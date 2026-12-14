//! T3b (docs/ANALYSIS-goal-gap-20261214.md §7): deterministic attribution of
//! UserPromptSubmit prompts to H3/H4/H5; anything unsure stays `U`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::{records, run};
use serde_json::{json, Value};
use std::path::Path;

fn prompt(dir: &Path, session: &str, p: &str) {
    let s = json!({"hook_event_name":"UserPromptSubmit","prompt":p,
        "session_id":session,"cwd":"/tmp/projx"})
    .to_string();
    let o = run(dir, &["hook", "user-prompt-submit"], Some(&s));
    assert_eq!(o.status.code(), Some(0));
}

fn bash(dir: &Path, session: &str, cmd: &str) {
    let s = json!({"hook_event_name":"PostToolUse","tool_name":"Bash",
        "tool_input":{"command":cmd},"tool_response":{"stdout":"","stderr":""},
        "session_id":session,"cwd":"/tmp/projx"})
    .to_string();
    assert_eq!(
        run(dir, &["hook", "post-tool-use"], Some(&s)).status.code(),
        Some(0)
    );
}

fn ask(dir: &Path, session: &str) {
    let s = json!({"hook_event_name":"PostToolUse","tool_name":"AskUserQuestion",
        "tool_input":{"questions":[{"question":"Which?"}]},
        "tool_response":{"answers":{"Which?":"A"}},
        "session_id":session,"cwd":"/tmp/projx"})
    .to_string();
    assert_eq!(
        run(dir, &["hook", "post-tool-use"], Some(&s)).status.code(),
        Some(0)
    );
}

/// Records produced by the user-prompt-submit hook, in order.
fn prompt_recs(dir: &Path) -> Vec<Value> {
    records(dir)
        .into_iter()
        .filter(|r| r["source"] == "hook:user-prompt-submit")
        .collect()
}

fn only_prompt_rec(p: &str) -> Value {
    let d = tempfile::tempdir().unwrap();
    prompt(d.path(), "s1", p);
    let mut v = prompt_recs(d.path());
    assert_eq!(v.len(), 1, "exactly one prompt record");
    v.remove(0)
}

fn assert_h5(p: &str) {
    let r = only_prompt_rec(p);
    assert_eq!(r["kind"], "H5", "prompt {p:?} must attribute to H5: {r}");
    assert!(
        r["rule"].as_str().is_some_and(|s| !s.is_empty()),
        "attributed record must carry a non-empty rule: {r}"
    );
}

fn assert_u(p: &str) {
    let r = only_prompt_rec(p);
    assert_eq!(r["kind"], "U", "prompt {p:?} must stay U: {r}");
    assert!(r.get("rule").is_none_or(Value::is_null), "U has no rule: {r}");
}

#[test]
fn ask_answer_itself_is_recorded_as_h3_and_following_prompt_is_not_double_counted() {
    let d = tempfile::tempdir().unwrap();
    ask(d.path(), "s1");
    prompt(d.path(), "s1", "ありがとう、続けて");
    let rs = records(d.path());
    assert_eq!(rs[0]["kind"], "H3");
    assert_eq!(rs[0]["source"], "hook:AskUserQuestion");
    let n_h3 = rs.iter().filter(|r| r["kind"] == "H3").count();
    assert_eq!(n_h3, 1, "the prompt after an answer must not become a 2nd H3");
}

#[test]
fn short_push_instruction_is_h5_with_rule() {
    assert_h5("pushして");
}

#[test]
fn short_rollout_merge_release_deploy_instructions_are_h5() {
    for p in ["rollout", "mergeして", "リリースして", "デプロイして"] {
        assert_h5(p);
    }
}

#[test]
fn long_prompt_that_merely_mentions_push_stays_u() {
    assert_u("push 処理で認証ヘッダが落ちるバグを調べて、原因と修正方針を説明してください。テストも追加して");
}

#[test]
fn negated_push_stays_u() {
    assert_u("pushしないで");
}

#[test]
fn ordinary_prompt_stays_u() {
    assert_u("この関数の挙動を教えて");
}

#[test]
fn prompt_right_after_gate_block_record_in_same_session_is_h4() {
    let d = tempfile::tempdir().unwrap();
    bash(d.path(), "s1", "reviewgate skip");
    prompt(d.path(), "s1", "そのまま進めて");
    let r = prompt_recs(d.path()).remove(0);
    assert_eq!(r["kind"], "H4", "{r}");
    assert!(r["rule"].as_str().is_some_and(|s| !s.is_empty()), "{r}");
}

#[test]
fn h4_attribution_does_not_cross_sessions() {
    let d = tempfile::tempdir().unwrap();
    bash(d.path(), "s1", "reviewgate skip");
    prompt(d.path(), "s2", "そのまま進めて");
    assert_eq!(prompt_recs(d.path())[0]["kind"], "U");
}

#[test]
fn only_the_first_prompt_after_a_block_is_h4() {
    let d = tempfile::tempdir().unwrap();
    bash(d.path(), "s1", "reviewgate skip");
    prompt(d.path(), "s1", "そのまま進めて");
    prompt(d.path(), "s1", "次はこれを見て");
    let ps = prompt_recs(d.path());
    assert_eq!(ps[0]["kind"], "H4");
    assert_eq!(ps[1]["kind"], "U");
}

#[test]
fn report_gives_u_ratio_and_per_rule_counts() {
    let d = tempfile::tempdir().unwrap();
    prompt(d.path(), "s1", "pushして");
    prompt(d.path(), "s1", "mergeして");
    prompt(d.path(), "s1", "これを説明して");
    prompt(d.path(), "s1", "あれも説明して");
    let o = run(d.path(), &["report", "--json"], None);
    let v: Value = serde_json::from_slice(&o.stdout).expect("report json");
    assert_eq!(v["counts"]["U"], 2);
    assert_eq!(v["counts"]["H5"], 2);
    assert_eq!(v["u_ratio"].as_f64(), Some(0.5), "u_ratio = U / total: {v}");
    let rules = v["rules"].as_object().expect("rules object");
    let sum: i64 = rules.values().map(|x| x.as_i64().unwrap()).sum();
    assert_eq!(sum, 2, "per-rule counts must sum to attributed records: {v}");
}
