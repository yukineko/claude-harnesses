// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Follow-up W2 (push review push-review-1d7fa5ca2): fde's P-condukt waiver
//! shares the repeat-ledger key "autoflow" with autoflow's own Stop hook. When
//! both hooks are installed, on the FIRST identical Stop whichever runs second
//! finds the marker the first one wrote, and fde would print
//! "autoflow: 同じ指摘の2度目のため通しました" (and log "2nd occurrence,
//! yielded") although the session's first Stop was blocked by autoflow.
//!
//! Reproduction without running autoflow: env A runs fde once to learn the
//! exact marker autoflow's hook writes for this finding (same gate key, same
//! reason fingerprint, `harness_core::repeat::observe`); env B is a fresh
//! session (same session id, no earlier fde Stop) into which that marker is
//! pre-created, then fde runs ONCE. That is the session's first fde Stop and
//! the first Stop overall, so no second occurrence may be claimed.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;
use std::path::PathBuf;

use stage3_p5_support::*;

const SESSION: &str = "w2-session";

fn repeat_dir(env: &Env) -> PathBuf {
    env.home()
        .join(".claude")
        .join("harness-state")
        .join("repeat")
        .join(SESSION)
}

#[test]
#[ignore = "RED(a8b3b4a1): backlog a8b3b4a1"]
fn autoflow_marker_from_the_same_stop_is_not_a_second_occurrence() {
    // Env A: learn the marker the (autoflow-equivalent) first block creates.
    let a = Env::for_session(SESSION);
    a.write_phase("continuing");
    a.pending(2);
    let first = a.run(false);
    first.assert_block();
    let seen: Vec<PathBuf> = fs::read_dir(repeat_dir(&a))
        .expect("first block must leave a ledger marker")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "seen"))
        .collect();
    assert_eq!(seen.len(), 1, "one marker expected: {seen:?}");

    // Env B: fresh state; only the marker autoflow's hook would have written.
    let b = Env::for_session(SESSION);
    b.write_phase("continuing");
    b.pending(2);
    let dir = repeat_dir(&b);
    fs::create_dir_all(&dir).unwrap();
    fs::copy(&seen[0], dir.join(seen[0].file_name().unwrap())).unwrap();

    let o = b.run(false);
    let waived = fs::read_to_string(dir.join("waivers.log")).unwrap_or_default();
    assert!(
        !o.system_message().contains("2度目") && !waived.contains("2nd occurrence"),
        "this is the session's first Stop; fde must not claim a second occurrence\n{}\nwaivers.log: {waived}",
        o.dbg()
    );
}
