// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 4: P-report and P-driver combine in one `fde stop-gate`
//! (docs/DESIGN-fde-stage3-flow-integration.md D-1: "どれかが block なら block").
//!
//! The session is the one that owns the engagement (`TEST_SESSION_ID`), and the
//! same session is the registered /flow driver, so both predicates apply to the
//! one Stop. `FDE_STATE_DIR` is the engagement's state dir, HOME / PATH / stubs
//! are the hermetic ones of `stage3_p4_support`.
//!
//! Not pinned (the design leaves it open): whether a block reason carries the
//! reasons of every blocking predicate, and how a condukt circuit trip (an
//! allow for P-driver) interacts with a P-report block.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod common;
mod stage3_p4_support;

use std::fs;

use common::{code, Engagement, TEST_SESSION_ID};
use stage3_p4_support::*;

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

fn fixture_for(e: &Engagement) -> Fixture {
    let mut f = Fixture::for_session(TEST_SESSION_ID);
    f.state = e.state.path.clone();
    f
}

/// Registered live driver with a pending, unclaimed task.
fn driver_has_work(f: &Fixture) {
    f.live_with_task();
}

/// Registered live driver with nothing left (no pending task, no claims).
fn driver_has_no_work(f: &Fixture) {
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
}

#[test]
fn report_incomplete_blocks_even_if_driver_has_no_work() {
    let e = target(false);
    let f = fixture_for(&e);
    driver_has_no_work(&f);
    let o = f.run(false);
    o.assert_block();
    assert!(o.reason().contains("R1"), "reason names R1\n{}", o.dbg());
    assert!(
        o.reason().contains("fde report"),
        "reason names `fde report`\n{}",
        o.dbg()
    );
}

#[test]
fn driver_work_blocks_even_if_report_is_clean() {
    let e = target(true);
    let f = fixture_for(&e);
    driver_has_work(&f);
    let o = f.run(false);
    o.assert_block();
    assert!(
        o.reason().contains(TASK_ID) || o.reason().contains(TASK_TITLE),
        "reason names the pending task\n{}",
        o.dbg()
    );
}

#[test]
fn both_predicates_block_blocks() {
    let e = target(false);
    let f = fixture_for(&e);
    driver_has_work(&f);
    f.run(false).assert_block();
    // Both are determined facts: re-entry still blocks.
    f.run(true).assert_block();
}

#[test]
fn both_predicates_clean_allows() {
    let e = target(true);
    let f = fixture_for(&e);
    driver_has_no_work(&f);
    let o = f.run(false);
    o.assert_allow();
    assert!(
        !o.blocked(),
        "report clean and no driver work must allow\n{}",
        o.dbg()
    );
}

#[test]
fn driver_undetermined_does_not_hide_a_report_block() {
    // P-driver cannot determine (UNCHECKED allow on its own); P-report knows
    // R1 is incomplete: the combined verdict is still block.
    let e = target(false);
    let f = fixture_for(&e);
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_unjudgeable();
    f.claims_empty();
    f.circuit_continue();
    let o = f.run(false);
    o.assert_block();
    assert!(o.reason().contains("R1"), "reason names R1\n{}", o.dbg());
}

#[test]
fn driver_undetermined_with_clean_report_is_an_unchecked_allow() {
    let e = target(true);
    let f = fixture_for(&e);
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_unjudgeable();
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn driver_work_blocks_a_driver_that_owns_no_target() {
    // No engagement at all (P-report: nothing owned -> clean); P-driver alone
    // decides.
    let f = Fixture::new();
    f.live_with_task();
    f.run(false).assert_block();
}
