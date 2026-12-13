// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P5-W (2026-12-14): `fde stop-gate`'s P-condukt block must obey the operator
//! ruling of 2026-09-18 「全 gate で 2度目は無条件に通す」
//! (`crates/harness-core/src/repeat.rs`: the second identical block of a gate
//! in one session is waived; autoflow does this via
//! `repeat::emit_stop_block("autoflow", reason)`).
//!
//! The fde port (`crates/fde/src/p_condukt/mod.rs` header) deliberately dropped
//! the waiver, so fde blocks the same condukt finding forever, also for
//! sessions that own no fde target (p_condukt runs for every session).
//!
//! Scope: P-condukt-only blocks (no fde target is owned, so P-report is
//! silent). Combined report/driver blocks are NOT covered here; see the
//! author's report for the conflict with existing tests.
//!
//! Isolation: `Env` gives each test its own sandboxed `HOME`, so the repeat
//! ledger (`<HOME>/.claude/harness-state`) and the session id
//! (`CLAUDE_CODE_SESSION_ID`) are per-test.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use serde_json::json;
use stage3_p5_support::*;

/// Session without an fde target, condukt run with two pending tasks.
fn first_block() -> (Env, String) {
    let env = Env::new();
    env.write_phase("continuing");
    env.pending(2);
    let o = env.run(false);
    o.assert_block();
    let reason = o.reason();
    assert!(reason.contains("/condukt"), "{}", o.dbg());
    (env, reason)
}

#[test]
fn control_first_occurrence_still_blocks() {
    let (_env, reason) = first_block();
    assert!(!reason.trim().is_empty());
}

#[test]
fn control_a_different_condukt_finding_is_not_waived() {
    // The ruling waives an IDENTICAL finding only. A different pending set is
    // a new finding and must still block.
    let (env, first) = first_block();
    env.write_run_state(json!([
        {"id": "other-a", "status": "pending"},
        {"id": "other-b", "status": "pending"},
        {"id": "other-c", "status": "failed"}
    ]));
    let o = env.run(false);
    o.assert_block();
    assert_ne!(
        o.reason(),
        first,
        "precondition: findings differ\n{}",
        o.dbg()
    );
}

#[test]
fn second_identical_condukt_block_is_waived_on_reentry() {
    let (env, first) = first_block();
    // The first block marks tasks `running`; re-establish the same pending set.
    env.pending(2);
    let o = env.run(true);
    // Precondition for "identical": if the gate blocks, its reason is the same.
    if o.blocked() {
        assert_eq!(o.reason(), first, "identical finding expected\n{}", o.dbg());
    }
    assert!(
        !o.blocked(),
        "2nd identical block in a session must be waived (ruling 2026-09-18)\n{}",
        o.dbg()
    );
    o.assert_exit0();
}

#[test]
fn second_identical_condukt_block_is_waived_without_reentry_flag() {
    let (env, first) = first_block();
    env.pending(2);
    let o = env.run(false);
    if o.blocked() {
        assert_eq!(o.reason(), first, "identical finding expected\n{}", o.dbg());
    }
    assert!(
        !o.blocked(),
        "2nd identical block in a session must be waived (ruling 2026-09-18)\n{}",
        o.dbg()
    );
    o.assert_exit0();
}
