// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 4: port of
//! `crates/flow/tests/backlog_20261121_stop_gate_counts_other_session_claimed_task.rs`
//! to `fde stop-gate` (P-driver).
//!
//! Defect pinned by the original (backlog, 2026-11-21): the gate counted, as the
//! driver's remaining work, a pending backlog task whose condukt claim is held
//! by ANOTHER live session's run (a task the loop's claim-skip gate forbids
//! this session to take), so the stop was blocked forever. Observed live:
//! `backlog next --claim` handed task 1564a3fc (hashkey c7a1bd84c0391373);
//! `condukt state is-claimed --hashkey c7a1bd84c0391373` exited 0 with
//! `{"claimed": true, "holder_run": "flow-62e92d16-..."}`.
//!
//! Same two tests and assertions; only the binary changed.
//!
//! DOES NOT PROVE: which hashkey a fix must query (the stub answers any
//! `is-claimed` call alike; see stage3_p4_stop_gate.rs for the hashkey check),
//! nor behaviour with several pending tasks where only some are claimed
//! elsewhere.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod stage3_p4_support;

use serde_json::json;
use stage3_p4_support::*;

const FLOW_SESSION: &str = "sess-flow-driver-eff985d3";
const OTHER_RUN: &str = "flow-62e92d16-0aef-402b-ad58-39425ad07ded";
const TASK: &str = "1564a3fc";
const HASHKEY: &str = "c7a1bd84c0391373";

/// Live driver registration, one pending task with HASHKEY, no claims held by
/// the session's own run, circuit continue.
fn live_driver_with_pending_task(f: &Fixture) {
    f.register(FLOW_SESSION);
    f.status_live(FLOW_SESSION);
    f.next_task_with(TASK, "rollout: pending plugin rollout", Some(HASHKEY));
    f.claims_empty();
    f.circuit_continue();
}

/// A pending task whose condukt claim is held by another live session's run
/// (is-claimed exit 0) while this session holds no claims: not this session's
/// remaining work, so the stop must not be blocked.
#[test]
fn stop_is_allowed_when_only_pending_task_is_claimed_by_another_session() {
    let f = Fixture::for_session(FLOW_SESSION);
    live_driver_with_pending_task(&f);
    let out = json!({"claimed": true, "holder_run": OTHER_RUN});
    f.is_claimed(&format!("{out}\n"), 0);
    let o = f.run(false);
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "a task whose condukt claim is held by another live session ({OTHER_RUN}) is not \
         this driver's work (claim-skip gate), so the stop must not be blocked\n{}\ncalls:\n{}",
        o.dbg(),
        f.calls()
    );
}

/// Control: identical setup but the task is NOT claimed anywhere (is-claimed
/// exit 1, `"claimed": false`) -- real remaining work, so the stop stays
/// blocked. Pins that the claim, not the setup, decides.
#[test]
fn control_stop_is_blocked_when_pending_task_is_unclaimed() {
    let f = Fixture::for_session(FLOW_SESSION);
    live_driver_with_pending_task(&f);
    f.is_claimed_unclaimed();
    let o = f.run(false);
    o.assert_exit0();
    assert!(
        o.blocked(),
        "an unclaimed pending task is remaining work: the stop must be blocked\n{}",
        o.dbg()
    );
    assert!(
        o.stdout.contains(TASK),
        "the block reason names the pending task\n{}",
        o.dbg()
    );
}
