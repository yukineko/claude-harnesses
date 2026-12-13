// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 4: port of
//! `crates/flow/tests/stop_gate_session_worktree_bucket_red_20261207.rs` to
//! `fde stop-gate` (P-driver).
//!
//! Defect pinned by the original (observed 2026-12-07): the gate treated a
//! session as a /flow driver merely because a record exists in the
//! `session-worktrees` bucket of the driver registry
//! (`~/.backlog/drivers/session-worktrees/<slug>.driver`, written by
//! `scripts/session-worktree-init.py` for EVERY session; it is a worktree-reap
//! registration unrelated to /flow). Once that worktree was deleted the
//! `backlog driver status --project <gone>` probe failed with ENOENT and the
//! gate blocked every stop.
//!
//! Spec: a record that exists ONLY in the `session-worktrees` bucket is not a
//! /flow driver registration; the gate must not block on it. The control puts
//! the identical record (same deleted project path) in the project-slug bucket:
//! it IS a driver registration; `backlog` cannot be found (no stub anywhere,
//! bare PATH, empty HOME), so liveness is undeterminable and the gate allows
//! UNCHECKED naming the liveness probe (ruling 2026-12-08), proving that the
//! record was treated as a driver (a non-driver never reaches the probe).
//!
//! DOES NOT PROVE: that a real driver with a live project still blocks (covered
//! by stage3_p4_stop_gate.rs); behaviour when both buckets hold a record for one
//! session; the real Claude Code hook environment.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod stage3_p4_support;

use stage3_p4_support::*;

const WT_BUCKET: &str = "session-worktrees";

/// A session worktree that has been deleted: the path does not exist.
fn gone_project(f: &Fixture) -> String {
    f.root.join("session-gone").to_string_lossy().into_owned()
}

#[test]
fn session_worktrees_bucket_record_is_not_a_flow_driver() {
    let f = Fixture::nowhere();
    f.register_record(WT_BUCKET, &gone_project(&f), SESSION);
    let o = f.run(false);
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "a session-worktrees-only record must not make this a /flow driver; the gate blocked\n{}",
        o.dbg()
    );
}

#[test]
fn control_project_bucket_record_is_still_a_driver() {
    let f = Fixture::nowhere();
    let gone = gone_project(&f);
    f.register_record(&Fixture::bucket_of(&gone), &gone, SESSION);
    let o = f.run(false);
    o.assert_exit0();
    // Ruling 2026-12-08: undeterminable liveness allows (unchecked) instead of
    // blocking. The control proves the record IS treated as a driver: the gate
    // probed driver liveness, which a non-driver never reaches.
    assert!(!o.blocked(), "undetermined must not block\n{}", o.dbg());
    assert!(
        o.stdout.contains("driver liveness"),
        "a project-bucket record is a real driver registration; expected the liveness probe to be named\n{}",
        o.dbg()
    );
}
