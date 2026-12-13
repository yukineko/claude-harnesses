// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Follow-up W1 (push review push-review-1d7fa5ca2): the P-condukt repeat
//! waiver (ruling 2026-09-18) applies only when P-condukt is the ONLY block.
//! A P-report block (owned, incomplete fde target) must never be waived, even
//! when P-condukt blocks the identical pending set on two consecutive Stops
//! (the repeat ledger says "yield" on the second one).
//!
//! Regression guard for a coverage gap; no defect is claimed. The existing
//! combine tests run the combined case only once, so the waiver path with a
//! P-report block was unobserved.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use common::{code, Engagement, TEST_SESSION_ID};
use stage3_p5_support::*;

fn incomplete_target_env() -> (Engagement, Env) {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1");
    let mut env = Env::for_session(TEST_SESSION_ID);
    env.f.state = e.state.path.clone();
    env.write_phase("continuing");
    let f = &env.f;
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.claims_empty();
    f.circuit_continue();
    (e, env)
}

#[test]
fn report_block_is_not_waived_on_identical_second_stop() {
    let (_e, env) = incomplete_target_env();
    env.pending(2);
    let first = env.run(false);
    first.assert_block();
    assert!(first.reason().contains("/condukt"), "{}", first.dbg());

    // Identical P-condukt pending set. With P-report blocking, the waiver arm
    // never consults the repeat ledger, so nothing was recorded for it; this
    // guards against a change that would let the P-condukt waiver swallow a
    // P-report block.
    env.pending(2);
    let second = env.run(false);
    second.assert_block();
    assert!(
        !second.system_message().contains("2度目"),
        "a P-report block must not be reported as waived\n{}",
        second.dbg()
    );
    // And again with the re-entry flag set.
    env.pending(2);
    env.run(true).assert_block();
}
