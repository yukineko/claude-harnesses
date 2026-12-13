// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 4: port of
//! `crates/flow/tests/stop_gate_sibling_bin_resolution_20261121.rs` to
//! `fde stop-gate` (P-driver).
//!
//! Defect pinned by the original (observed twice on 2026-11-21): the gate
//! spawned `backlog` / `condukt` by bare name from `$PATH`, but hook processes
//! do NOT inherit the plugin `bin/` dirs on `$PATH`
//! (`harness_core::plugin_bin`, measured 2026-08-21), so every Stop was
//! "could not determine ... No such file or directory (os error 2)".
//!
//! DECISION for the fde port (recorded here, to be reviewed): the fde equivalent
//! of "sibling binary resolution" is that the `fde` binary itself resolves the
//! sibling plugin binaries `backlog` and `condukt` independently of `$PATH`, by
//! `harness_core::plugin_bin::resolve` (plugin cache
//! `$HOME/.claude/plugins/cache/yukineko/<name>/<ver>/bin/<name>` first, `$PATH`
//! second). fde has no sibling binary of its own to look up for P-driver:
//! `fde` does not bundle backlog/condukt. The test therefore installs the stubs
//! ONLY in the deployed cache of a temp HOME, runs with `PATH=/usr/bin:/bin`
//! (no stub on it), and asserts the DETERMINED work-remains block; the control
//! has the stubs on `PATH` only. A third test pins that no stub anywhere is an
//! UNCHECKED allow, not a clean pass.
//!
//! DOES NOT PROVE: which version dir is picked when several exist (unit-tested
//! in harness-core); behaviour when the cache is unreadable; the real Claude
//! Code hook environment (a minimal `PATH` stands in for it).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod stage3_p4_support;

use stage3_p4_support::*;

fn assert_determined_work_block(o: &Outcome) {
    o.assert_block();
    let reason = o.reason();
    assert!(
        !reason.contains("No such file or directory") && !reason.contains("could not determine"),
        "the sibling binaries exist; liveness must be determined\n{}",
        o.dbg()
    );
    assert!(
        reason.contains(TASK_ID) || reason.contains(TASK_TITLE),
        "expected the determined work-remains reason naming the task\n{}",
        o.dbg()
    );
}

#[test]
fn stop_gate_finds_backlog_in_plugin_cache_without_path() {
    let f = Fixture::cache_only();
    f.live_with_task();
    let o = f.run(false);
    assert_determined_work_block(&o);
}

#[test]
fn control_stubs_on_path_give_determined_block() {
    let f = Fixture::new();
    f.live_with_task();
    let o = f.run(false);
    assert_determined_work_block(&o);
}

#[test]
fn no_stub_anywhere_is_undetermined_not_clean() {
    // Neither cache nor PATH has backlog: a registered driver whose liveness
    // cannot be probed is an UNCHECKED allow (never silent, never a block).
    let f = Fixture::nowhere();
    f.live_with_task();
    let o = f.run(false);
    assert_undetermined_allow(&o);
}
