// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 6 (A5): autoflow's Tier-2 delegation-record advisory ported
//! into `fde stop-gate` (docs/DESIGN-fde-stage3-flow-integration.md).
//!
//! Ports `crates/autoflow/src/delegation_audit.rs`'s unit tests and
//! `crates/autoflow/tests/hook_contract.rs::claim_delegation_advisory_once`
//! to the CLI. Same on-disk contract as autoflow (D-5): the session state
//! `~/.autoflow/state/<session>.json` carries `delegation_audit_warned`, the
//! operator escapes are `~/.autoflow/config.toml` / `AUTOFLOW_DISABLE`.
//!
//! autoflow's order, which the port must keep: operator escapes -> explicit
//! user stop (silent allow) -> live-driver stand-down -> (phase
//! `record_requested` / `continuing` only) delegation audit -> pending-run
//! check. The audit fires at most once per session (the flag is persisted),
//! does NOT depend on `stop_hook_active`, and needs all three of: a
//! /flow-driven session (an executed `backlog lock acquire`), a run id the
//! session's own executed commands / observed outputs mention that has a
//! terminal task, and no executed `fugu-router record ... flow-delegation|
//! --delegation`. Prose never counts as evidence in either direction.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod common;
mod stage3_p4_support;
mod stage3_p5_support;
mod stage3_p6_support;

use std::fs;

use common::{code, Engagement, TEST_SESSION_ID};
use serde_json::json;
use stage3_p5_support::*;
use stage3_p6_support::*;

fn env_in(phase: &str, tasks: serde_json::Value) -> Env {
    let env = Env::new();
    env.write_phase(phase);
    env.write_run_state(tasks);
    env
}

/// A completed-and-pending run: one `verified`, one `pending` task.
fn mixed() -> serde_json::Value {
    json!([{"id": "t1", "status": "verified"}, {"id": "t2", "status": "pending"}])
}

fn all_verified() -> serde_json::Value {
    json!([{"id": "t1", "status": "verified"}])
}

fn audit_block(env: &Env, stop_hook_active: bool) {
    let o = env.run(stop_hook_active);
    o.assert_block();
    assert!(o.reason().contains(ADVISORY_CMD), "{}", o.dbg());
}

fn no_audit(env: &Env) {
    let o = env.run(false);
    assert!(
        !o.reason().contains("flow-delegation"),
        "the audit must not fire\n{}",
        o.dbg()
    );
}

// ---- the audit fires (claim_delegation_advisory_once)

#[test]
fn flow_run_completed_without_a_record_blocks_with_the_advisory() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, false);
    assert_eq!(warned(&env), Some(true), "{:?}", env.state_value());
}

#[test]
fn the_advisory_fires_in_record_requested_too() {
    let env = env_in("record_requested", mixed());
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, false);
}

#[test]
fn the_advisory_is_not_repeated_and_the_pending_branch_speaks_next() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, false);

    // The first (audit) block did not touch the run; set it up as autoflow's
    // test does and stop again.
    env.write_run_state(mixed());
    let o = env.run(false);
    o.assert_block();
    assert!(!o.reason().contains("flow-delegation"), "{}", o.dbg());
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#[test]
fn the_audit_does_not_wait_for_pending_work() {
    // autoflow checks the audit BEFORE the pending-emptiness branch: a run
    // that is entirely finished is exactly the case the audit is for.
    let env = env_in("continuing", all_verified());
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, false);
    // Once warned, a finished run with nothing else to do allows.
    env.run(false).assert_allow();
}

#[test]
fn a_failed_task_counts_as_a_completion() {
    let env = env_in("continuing", json!([{"id": "t1", "status": "failed"}]));
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, false);
}

#[test]
fn the_audit_ignores_stop_hook_active() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, true);
    assert_eq!(warned(&env), Some(true));
}

#[test]
fn the_run_id_may_come_only_from_an_observed_tool_result() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&[
        bash_line("backlog lock acquire --task t1"),
        bash_line("condukt state init"),
        result_line(RID),
    ]);
    audit_block(&env, false);
}

#[test]
fn the_run_id_may_come_from_a_run_flag_of_a_condukt_command() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&[
        bash_line("backlog lock acquire --task t1"),
        bash_line(&format!("condukt state set --run {RID} --status verified")),
    ]);
    audit_block(&env, false);
}

#[test]
fn an_idle_session_with_enough_activity_becomes_continuing_and_is_audited() {
    let env = Env::new();
    env.write_phase("idle");
    env.write_metrics(100, 100);
    env.write_run_state(mixed());
    env.write_transcript(&flow_driven(RID));
    audit_block(&env, false);
}

// ---- the audit does not fire

#[test]
fn a_session_that_never_acquired_the_backlog_lock_is_not_audited() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&[
        bash_line("condukt state init"),
        result_line(RID),
        bash_line(&format!("condukt state set --run {RID} --status verified")),
    ]);
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn skill_documentation_quoting_the_lock_command_is_not_evidence() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&[
        prose_line(
            "Step 2: run `backlog lock acquire --task <id>`; afterwards \
             `fugu-router record --class \"flow-delegation\" --delegation <fork|inline>`",
        ),
        bash_line("condukt state init"),
        result_line(RID),
    ]);
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_flow_session_without_any_run_id_is_not_audited() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&[bash_line("backlog lock acquire --task t1")]);
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_run_id_in_prose_or_a_non_condukt_command_is_not_attributed() {
    let env = env_in("continuing", all_verified());
    env.write_transcript(&[
        bash_line("backlog lock acquire --task t1"),
        prose_line(&format!("see {RID} in the docs for an example")),
        bash_line(&format!("echo {RID}")),
    ]);
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_run_with_no_terminal_task_is_not_audited() {
    let env = env_in(
        "continuing",
        json!([{"id": "t1", "status": "pending"}, {"id": "t2", "status": "running"}]),
    );
    env.write_transcript(&flow_driven(RID));
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_run_id_that_is_not_a_run_on_disk_is_not_audited() {
    // The run on disk is verified, but it is not the run this session named.
    let env = env_in("continuing", all_verified());
    env.write_transcript(&flow_driven(OTHER_RID));
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn no_run_file_at_all_is_not_audited() {
    let env = Env::new();
    env.write_phase("continuing");
    env.write_transcript(&flow_driven(RID));
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn an_executed_record_with_flow_delegation_clears_the_audit() {
    let env = env_in("continuing", all_verified());
    let mut lines = flow_driven(RID);
    lines.push(bash_line(
        "fugu-router record --class flow-delegation --delegation fork --run x",
    ));
    env.write_transcript(&lines);
    no_audit(&env);
    env.run(false).assert_allow();
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn an_executed_record_with_only_the_delegation_flag_clears_the_audit() {
    let env = env_in("continuing", all_verified());
    let mut lines = flow_driven(RID);
    lines.push(bash_line(
        "fugu-router record --delegation inline --task t1",
    ));
    env.write_transcript(&lines);
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_record_command_quoted_only_in_prose_does_not_clear_the_audit() {
    let env = env_in("continuing", mixed());
    let mut lines = flow_driven(RID);
    lines.push(prose_line(
        "remember: fugu-router record --class flow-delegation --delegation fork",
    ));
    env.write_transcript(&lines);
    audit_block(&env, false);
}

#[test]
fn a_fugu_router_command_that_is_not_a_delegation_record_does_not_clear_it() {
    let env = env_in("continuing", mixed());
    let mut lines = flow_driven(RID);
    lines.push(bash_line("fugu-router record --class other --task t1"));
    lines.push(bash_line("fugu-router audit-recent"));
    lines.push(bash_line("echo flow-delegation --delegation"));
    env.write_transcript(&lines);
    audit_block(&env, false);
}

#[test]
fn an_empty_transcript_is_not_audited() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&[]);
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_missing_transcript_file_is_not_audited() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&flow_driven(RID));
    fs::remove_file(&env.f.transcript).unwrap();
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn corrupt_transcript_lines_are_skipped_not_fatal() {
    let env = env_in("continuing", mixed());
    let mut lines = vec!["{ not json".to_owned()];
    lines.extend(flow_driven(RID));
    env.write_transcript(&lines);
    audit_block(&env, false);
}

#[test]
fn an_idle_session_with_little_activity_is_not_audited() {
    let env = Env::new();
    env.write_phase("idle");
    env.write_metrics(0, 0);
    env.write_run_state(mixed());
    env.write_transcript(&flow_driven(RID));
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_done_session_is_not_audited() {
    let env = env_in("done", mixed());
    env.write_transcript(&flow_driven(RID));
    no_audit(&env);
    assert_ne!(warned(&env), Some(true));
}

// ---- earlier exits of autoflow's order win and do not consume the audit

#[test]
fn an_already_warned_session_is_not_warned_again() {
    let env = env_in("continuing", mixed());
    env.write_state_json(json!({"phase": "continuing", "delegation_audit_warned": true}));
    env.write_transcript(&flow_driven(RID));
    no_audit(&env);
}

#[test]
fn autoflow_disable_wins_and_leaves_the_flag_unset() {
    let env = env_in("continuing", mixed());
    env.write_transcript(&flow_driven(RID));
    let o = env.run_env(false, &[("AUTOFLOW_DISABLE", "1")]);
    assert_silent(&o);
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn enabled_false_in_the_config_wins_and_leaves_the_flag_unset() {
    let env = env_in("continuing", mixed());
    env.write_config("enabled = false\n");
    env.write_transcript(&flow_driven(RID));
    assert_silent(&env.run(false));
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn an_explicit_user_stop_allows_and_does_not_consume_the_audit() {
    let env = env_in("continuing", mixed());
    let mut lines = flow_driven(RID);
    lines.push(Env::user_line("止めて"));
    env.write_transcript(&lines);
    let o = env.run(false);
    o.assert_allow();
    assert!(!o.blocked(), "{}", o.dbg());
    assert_ne!(warned(&env), Some(true), "an explicit stop must not warn");

    // The user keeps working: the audit still applies on a later stop.
    let mut later = flow_driven(RID);
    later.push(Env::user_line("止めて"));
    later.push(Env::user_line("やっぱり続きをお願いします"));
    env.write_transcript(&later);
    audit_block(&env, false);
}

#[test]
#[ignore = "RED(96a4e1d4): AskUserQuestion stop answer blocked by fugu-router delegation audit"]
fn an_askuserquestion_stop_answer_allows_without_the_audit() {
    let env = env_in("continuing", mixed());
    let ask = json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_ask","name":"AskUserQuestion","input":{"questions":[]}}]}})
    .to_string();
    let ans = json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":"toolu_ask","content":"終了する"}]}})
    .to_string();
    let mut lines = flow_driven(RID);
    lines.push(ask);
    lines.push(ans);
    env.write_transcript(&lines);
    let o = env.run(false);
    o.assert_allow();
    assert!(!o.blocked(), "{}", o.dbg());
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn a_live_driver_for_the_project_stands_down_before_the_audit() {
    let env = env_in("continuing", mixed());
    env.lock_live_other();
    env.write_transcript(&flow_driven(RID));
    let o = env.run(false);
    assert!(!o.blocked(), "{}", o.dbg());
    assert_ne!(warned(&env), Some(true));
}

#[test]
fn an_unreadable_run_state_is_the_undetermined_block_not_the_audit() {
    // A run file that cannot be parsed has no determinable completion, so the
    // audit stays silent and the existing undetermined handling speaks.
    let env = Env::new();
    env.write_phase("continuing");
    env.write_run_state_raw("{ this is not json ");
    env.write_transcript(&flow_driven(RID));
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("判定不能"), "{}", o.dbg());
    assert!(!o.reason().contains("flow-delegation"), "{}", o.dbg());
    assert_ne!(warned(&env), Some(true));
}

// ---- combining with the other predicates (P-report, P-driver)

/// Ratified target (owner = TEST_SESSION_ID), R1 RED with the flag absent
/// (P-report: not done). With `finish`, R1 is then GREEN (P-report: clean).
fn target(finish: bool) -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1");
    if finish {
        fs::write(&flag, "").unwrap();
        let green = e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd]);
        assert_eq!(code(&green), Some(0), "GREEN R1");
    }
    e
}

fn combined_env(e: &Engagement, tasks: serde_json::Value) -> Env {
    let mut env = Env::for_session(TEST_SESSION_ID);
    env.f.state = e.state.path.clone();
    env.write_phase("continuing");
    env.write_run_state(tasks);
    env.write_transcript(&flow_driven(RID));
    env
}

fn driver_has_no_work(env: &Env) {
    let f = &env.f;
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
}

fn driver_has_work(env: &Env) {
    env.f.live_with_task();
}

#[test]
fn the_audit_block_is_a_block_when_report_and_driver_are_clean() {
    let e = target(true);
    let env = combined_env(&e, all_verified());
    driver_has_no_work(&env);
    audit_block(&env, false);
}

#[test]
fn the_audit_block_is_not_hidden_by_an_incomplete_report() {
    let e = target(false);
    let env = combined_env(&e, all_verified());
    driver_has_no_work(&env);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains(ADVISORY_CMD), "{}", o.dbg());
    assert_eq!(warned(&env), Some(true));
}

#[test]
fn the_audit_block_is_not_hidden_by_a_driver_with_work() {
    let e = target(true);
    let env = combined_env(&e, all_verified());
    driver_has_work(&env);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains(ADVISORY_CMD), "{}", o.dbg());
}

#[test]
fn after_the_audit_a_clean_condukt_does_not_unblock_an_incomplete_report() {
    let e = target(false);
    let env = combined_env(&e, all_verified());
    driver_has_no_work(&env);
    env.run(false).assert_block(); // the audit block
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("R1"), "{}", o.dbg());
    assert!(!o.reason().contains("flow-delegation"), "{}", o.dbg());
}

#[test]
fn once_everything_is_clean_and_warned_the_stop_is_allowed() {
    let e = target(true);
    let env = combined_env(&e, all_verified());
    driver_has_no_work(&env);
    audit_block(&env, false);
    let o = env.run(false);
    o.assert_allow();
    assert!(!o.blocked(), "{}", o.dbg());
}

#[test]
fn a_recorded_delegation_lets_clean_predicates_allow() {
    let e = target(true);
    let env = combined_env(&e, all_verified());
    driver_has_no_work(&env);
    let mut lines = flow_driven(RID);
    lines.push(bash_line(
        "fugu-router record --class flow-delegation --delegation fork",
    ));
    env.write_transcript(&lines);
    let o = env.run(false);
    o.assert_allow();
    assert!(!o.blocked(), "{}", o.dbg());
}

#[test]
fn an_explicit_stop_beats_the_audit_with_report_and_driver_clean() {
    let e = target(true);
    let env = combined_env(&e, all_verified());
    driver_has_no_work(&env);
    let mut lines = flow_driven(RID);
    lines.push(Env::user_line("止めて"));
    env.write_transcript(&lines);
    let o = env.run(false);
    o.assert_allow();
    assert!(!o.blocked(), "{}", o.dbg());
    assert_ne!(warned(&env), Some(true));
}
