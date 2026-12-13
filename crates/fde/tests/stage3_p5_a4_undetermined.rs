// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 5 (A4): a condukt run-state P-condukt could not read is never
//! "no work left". First stop: block with a reason that says it could not
//! determine, phase untouched. `stop_hook_active` re-entry: allow with one
//! `systemMessage`, recorded as `bounded_allow` in `~/.autoflow/state/log.jsonl`.
//!
//! Ports `crates/autoflow/tests/undetermined_stop.rs`,
//! `quiet_bounded_allow.rs` and `hook_contract.rs::claim_undetermined_*`.
//!
//! The load-bearing hazard (autoflow audit §4.4, FAULT B): `done` is a latch,
//! so an unreadable run-state that collapsed into an empty pending set would
//! silence the gate for the rest of the session on the strength of an
//! observation that was never made.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;

use serde_json::json;
use stage3_p5_support::*;

fn env_in(phase: &str) -> Env {
    let env = Env::new();
    env.write_phase(phase);
    env
}

fn assert_undetermined_block_without_latch(env: &Env, phase: &str) {
    let o = env.run(false);
    o.assert_block();
    assert!(
        o.reason().contains("判定不能"),
        "reason must say it could not determine\n{}",
        o.dbg()
    );
    assert_ne!(env.phase().as_deref(), Some("done"), "must not latch done");
    assert_eq!(env.phase().as_deref(), Some(phase));
}

#[test]
fn a4_a_task_without_status_makes_the_whole_run_undetermined() {
    // Valid JSON, but one task omits `status`: the run cannot be read as a
    // whole, even though t2 is a healthy pending task.
    let env = env_in("record_requested");
    env.write_run_state(json!([{"id": "t1"}, {"id": "t2", "status": "pending"}]));
    assert_undetermined_block_without_latch(&env, "record_requested");
}

#[test]
fn a4_an_unparseable_run_state_is_undetermined() {
    let env = env_in("record_requested");
    env.write_run_state_raw("{ this is not json ");
    assert_undetermined_block_without_latch(&env, "record_requested");
}

#[test]
fn a4_an_empty_run_file_is_undetermined() {
    let env = env_in("continuing");
    env.write_run_state_raw("");
    assert_undetermined_block_without_latch(&env, "continuing");
}

#[test]
fn a4_an_unreadable_run_state_directory_is_undetermined() {
    // A directory named like a run file cannot be read as one.
    let env = env_in("continuing");
    fs::create_dir_all(env.run_path()).unwrap();
    assert_undetermined_block_without_latch(&env, "continuing");
}

#[test]
fn a4_the_session_state_file_is_left_untouched_by_an_undetermined_stop() {
    for phase in ["continuing", "record_requested"] {
        let env = env_in(phase);
        env.write_run_state_raw("{ this is not json ");
        let before = fs::read(env.state_path()).unwrap();
        env.run(false).assert_block();
        assert_eq!(
            fs::read(env.state_path()).unwrap(),
            before,
            "{phase}: state file must be byte-identical"
        );
    }
}

#[test]
fn a4_an_undetermined_stop_does_not_modify_the_run_file() {
    let env = env_in("continuing");
    env.write_run_state_raw("{ this is not json ");
    let before = fs::read(env.run_path()).unwrap();
    env.run(false).assert_block();
    assert_eq!(fs::read(env.run_path()).unwrap(), before);
}

#[test]
fn a4_reentry_is_a_bounded_allow_with_one_logged_system_message() {
    let env = env_in("record_requested");
    env.write_run_state_raw("{ this is not json ");
    let o = env.run(true);
    assert_bounded_allow(&o);
    assert_eq!(
        o.stdout.trim().lines().count(),
        1,
        "exactly one line on stdout\n{}",
        o.dbg()
    );
    let lines = env.log_lines();
    let rec = lines
        .iter()
        .rev()
        .find(|r| r["event"] == "bounded_allow")
        .unwrap_or_else(|| panic!("no bounded_allow in {}", env.log_path().display()));
    assert!(rec.get("session_id").is_some(), "{rec}");
    assert!(rec["what"].as_str().is_some_and(|s| !s.is_empty()), "{rec}");
    let why = rec["why"].as_str().unwrap_or_default();
    assert!(!why.is_empty(), "{rec}");
    assert!(
        !o.stdout.contains(why),
        "the long why stays in the log, not on stdout\n{}",
        o.dbg()
    );
    assert_ne!(env.phase().as_deref(), Some("done"));
}

#[test]
fn a4_first_stop_blocks_and_the_chain_continues_to_a_bounded_allow() {
    let env = env_in("continuing");
    env.write_run_state_raw("{ this is not json ");
    env.run(false).assert_block();
    assert_bounded_allow(&env.run(true));
}

#[test]
fn a4_once_the_run_state_is_readable_again_it_is_judged_normally() {
    let env = env_in("continuing");
    env.write_run_state_raw("{ this is not json ");
    assert_bounded_allow(&env.run(true));
    env.pending(2);
    env.run(false).assert_block();
}

#[test]
fn a4_control_a_readable_empty_run_still_latches_done_silently() {
    // Anti-vacuity: the hazard above is about unreadable state only.
    let env = env_in("record_requested");
    env.write_run_state(json!([{"id": "t1", "status": "verified"}]));
    assert_silent(&env.run(false));
    assert_eq!(env.phase().as_deref(), Some("done"));
}

#[test]
fn a4_the_queue_is_not_the_gates_business() {
    // `backlog list` answering with an open item must not nudge: the retired
    // queue arm (2026-08-20) stays retired. The stub's `list` prints nothing and
    // exits 0; a gate that consulted the queue would have to treat that as
    // undetermined, so a silent latch proves the queue is not consulted.
    let env = env_in("record_requested");
    env.write_run_state(json!([{"id": "t1", "status": "verified"}]));
    assert_silent(&env.run(false));
    assert!(
        !env.f.calls().contains("backlog\t") || !env.f.calls().contains("\tlist"),
        "the gate must not consult `backlog list`\n{}",
        env.f.calls()
    );
}
