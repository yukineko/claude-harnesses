// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 5: P-condukt combines with P-report and P-driver in the one
//! `fde stop-gate` (docs/DESIGN-fde-stage3-flow-integration.md D-1: "どれかが
//! block なら block。block が無く判定不能があれば、その述語の現行の扱い").
//!
//! The session owns the engagement (`TEST_SESSION_ID`) and is the registered
//! /flow driver; the condukt run of the project is the one P-condukt reads.
//! The stubbed `backlog lock status` (P-condukt's liveness probe) is
//! independent of the stubbed driver registry P-driver reads, so a registered
//! driver does not make P-condukt stand down here unless a test says so.
//!
//! What must hold:
//! * a P-condukt block is a block even when P-report and P-driver are clean;
//! * P-condukt's own undetermined handling (A4: first stop block, re-entry
//!   allow with a systemMessage) never hides a P-report or P-driver block, and
//!   neither does its silent stand-down (A2) nor the operator escapes (A8);
//! * an explicit user stop (A3) applies to P-condukt.
//!
//! Not pinned (the design leaves it open): whether a block reason carries the
//! reasons of every blocking predicate on the first stop. Where a test needs a
//! reason it is one where only ONE predicate blocks.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;

use common::{code, Engagement, TEST_SESSION_ID};
use stage3_p5_support::*;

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

fn env_for(e: &Engagement) -> Env {
    let mut env = Env::for_session(TEST_SESSION_ID);
    env.f.state = e.state.path.clone();
    env.write_phase("continuing");
    env
}

/// Registered live driver with nothing left (P-driver: clean).
fn driver_has_no_work(env: &Env) {
    let f = &env.f;
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
}

/// Registered live driver with a pending unclaimed task (P-driver: block).
fn driver_has_work(env: &Env) {
    env.f.live_with_task();
}

fn condukt_done(env: &Env) {
    env.write_run_state(serde_json::json!([{"id": "t1", "status": "verified"}]));
}

fn condukt_unreadable(env: &Env) {
    env.write_run_state_raw("{ this is not json ");
}

#[test]
fn condukt_pending_blocks_even_when_report_and_driver_are_clean() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#[test]
fn condukt_pending_blocks_on_reentry_with_report_and_driver_clean() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.run(false).assert_block();
    // The first block marked the tasks fresh `running`; re-establish pending
    // work so re-entry sees a determined block. A DIFFERENT pending set (3, not
    // 2) is a new finding: the repeat ledger (user ruling 2026-09-18, "2度目は
    // 無条件に通す") waives only an identical second block, which
    // backlog_20261214_p_condukt_repeat_waiver.rs pins.
    env.pending(3);
    env.run(true).assert_block();
}

#[test]
fn everything_clean_allows() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    condukt_done(&env);
    let o = env.run(false);
    o.assert_allow();
    assert!(!o.blocked(), "{}", o.dbg());
}

#[test]
fn a_condukt_block_alongside_a_report_block_is_a_block() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.run(false).assert_block();
}

#[test]
fn a_condukt_block_alongside_a_driver_block_is_a_block() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_work(&env);
    env.pending(2);
    env.run(false).assert_block();
}

#[test]
fn clean_condukt_does_not_unblock_an_incomplete_report() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    condukt_done(&env);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("R1"), "{}", o.dbg());
}

// ---- A4: P-condukt undetermined

#[test]
fn undetermined_condukt_blocks_first_then_allows_visibly_on_reentry() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    condukt_unreadable(&env);

    let first = env.run(false);
    first.assert_block();
    assert!(first.reason().contains("判定不能"), "{}", first.dbg());

    let again = env.run(true);
    again.assert_allow();
    assert!(
        again.system_message().contains("判定不能"),
        "re-entry allow must carry the systemMessage\n{}",
        again.dbg()
    );
    assert!(
        env.log_lines()
            .iter()
            .any(|r| r["event"] == "bounded_allow"),
        "the bounded allow is logged in {}",
        env.log_path().display()
    );
}

#[test]
fn undetermined_condukt_on_reentry_never_hides_a_report_block() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    condukt_unreadable(&env);
    let o = env.run(true);
    o.assert_block();
    assert!(
        o.reason().contains("R1") && o.reason().contains("fde report"),
        "only P-report blocks here, so its reason must be the block's\n{}",
        o.dbg()
    );
}

#[test]
fn undetermined_condukt_on_reentry_never_hides_a_driver_block() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_work(&env);
    condukt_unreadable(&env);
    let o = env.run(true);
    o.assert_block();
    let r = o.reason();
    assert!(
        r.contains(TASK_ID) || r.contains(TASK_TITLE),
        "only P-driver blocks here, so its reason must be the block's\n{}",
        o.dbg()
    );
}

#[test]
fn undetermined_condukt_with_report_and_driver_blocking_blocks_on_first_stop() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_work(&env);
    condukt_unreadable(&env);
    env.run(false).assert_block();
}

#[test]
fn undetermined_liveness_on_reentry_never_hides_a_report_block() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    condukt_done(&env);
    env.lock_raw("garbage not json\n", 0);
    let o = env.run(true);
    o.assert_block();
    assert!(o.reason().contains("R1"), "{}", o.dbg());
}

// ---- A2: stand-down, A8: operator escapes — neither hides the other predicates

#[test]
fn a_condukt_stand_down_does_not_hide_a_report_block() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.lock_live_other();
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("R1"), "{}", o.dbg());
}

#[test]
fn a_condukt_stand_down_does_not_hide_a_driver_block() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_work(&env);
    env.pending(2);
    env.lock_live_other();
    let o = env.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(r.contains(TASK_ID) || r.contains(TASK_TITLE), "{}", o.dbg());
    assert!(
        !r.contains("/condukt に残課題") && !r.contains("condukt に残課題"),
        "the stood-down P-condukt must not contribute its reason\n{}",
        o.dbg()
    );
}

#[test]
fn a_condukt_stand_down_with_clean_report_and_driver_allows() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.lock_live_other();
    env.run(false).assert_allow();
}

#[test]
fn autoflow_disable_silences_only_p_condukt() {
    // Report incomplete: still a block, and it is P-report's.
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    let o = env.run_env(false, &[("AUTOFLOW_DISABLE", "1")]);
    o.assert_block();
    assert!(o.reason().contains("R1"), "{}", o.dbg());

    // Driver has work: still a block.
    let e = target(true);
    let env = env_for(&e);
    driver_has_work(&env);
    env.pending(2);
    env.run_env(false, &[("AUTOFLOW_DISABLE", "1")])
        .assert_block();

    // Everything else clean: the escape lets the pending condukt run through.
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.run_env(false, &[("AUTOFLOW_DISABLE", "1")])
        .assert_allow();
}

#[test]
fn config_enabled_false_silences_only_p_condukt() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.write_config("enabled = false\n");
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("R1"), "{}", o.dbg());

    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.write_config("enabled = false\n");
    env.run(false).assert_allow();
}

// ---- A3: explicit user stop

#[test]
fn explicit_user_stop_allows_a_condukt_block() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.write_transcript(&[Env::user_line("止めて")]);
    env.run(false).assert_allow();
    assert_ne!(env.phase().as_deref(), Some("done"), "A3 is not latched");
}

#[test]
fn explicit_user_stop_allows_condukt_and_report_blocks_together() {
    let e = target(false);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.write_transcript(&[Env::user_line("please stop")]);
    env.run(false).assert_allow();
}

#[test]
fn explicit_user_stop_allows_an_undetermined_condukt() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    condukt_unreadable(&env);
    env.write_transcript(&[Env::user_line("止めて")]);
    env.run(false).assert_allow();
}

#[test]
fn after_an_explicit_stop_a_later_ordinary_message_blocks_again() {
    let e = target(true);
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    env.write_transcript(&[Env::user_line("止めて")]);
    env.run(false).assert_allow();
    env.write_transcript(&[
        Env::user_line("止めて"),
        Env::user_line("続きをお願いします"),
    ]);
    env.run(false).assert_block();
}
