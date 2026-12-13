// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 5 (A2, and A4 for the liveness answer): P-condukt stands down
//! silently while another live driver drives this project's queue, and an
//! answer it could not obtain is never read as "no driver".
//!
//! Ports `crates/autoflow/tests/undetermined_liveness.rs` (A-, C-, F-groups)
//! and the live-driver cases of `hook_contract.rs` to `fde stop-gate`.
//!
//! Liveness is asked of `backlog lock status --project <repo root>`:
//! * `none` -> observed idle (the ONLY bare output that means free);
//! * an object with a truthy `stale` -> only dead registrations remain: idle;
//! * any other JSON object -> a live driver: stand down SILENTLY (A2);
//! * `{"undetermined": true, ...}`, empty, non-JSON, a non-zero exit, or a
//!   `backlog` that cannot be started -> undetermined (A4): first stop blocks
//!   with a reason (phase untouched), `stop_hook_active` re-entry allows with
//!   one `systemMessage` and a `bounded_allow` line in
//!   `~/.autoflow/state/log.jsonl`;
//! * `backlog` installed nowhere -> observed "no registry": no stand-down.
//!
//! Not pinned: the exact `systemMessage` text beyond containing `判定不能`
//! (autoflow pinned `autoflow: 判定不能のまま通しました`, but the combined hook
//! may word it differently).

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use stage3_p5_support::*;

/// A session in the continuation branch with pending work, so that anything
/// other than a stand-down or an undetermined answer would block.
fn env_with_work() -> Env {
    let env = Env::new();
    env.write_phase("record_requested");
    env.pending(2);
    env
}

fn assert_visible_undetermined_block(env: &Env, o: &Outcome) {
    o.assert_block();
    assert!(
        o.reason().contains("判定不能"),
        "the reason must say it could not determine\n{}",
        o.dbg()
    );
    assert_eq!(
        env.phase().as_deref(),
        Some("record_requested"),
        "undetermined liveness must not latch or move the phase"
    );
    assert_eq!(
        env.statuses(),
        vec![
            ("t1".to_string(), "pending".to_string()),
            ("t2".to_string(), "pending".to_string())
        ],
        "an undetermined stop must not mark tasks running"
    );
}

fn assert_bounded_allow_logged(env: &Env, o: &Outcome) {
    assert_bounded_allow(o);
    assert_eq!(
        o.stdout.trim().lines().count(),
        1,
        "the bounded allow prints exactly one line\n{}",
        o.dbg()
    );
    let lines = env.log_lines();
    let rec = lines
        .iter()
        .rev()
        .find(|r| r["event"] == "bounded_allow")
        .unwrap_or_else(|| panic!("no bounded_allow line in {}", env.log_path().display()));
    assert!(rec.get("session_id").is_some(), "{rec}");
    assert!(rec["what"].as_str().is_some_and(|s| !s.is_empty()), "{rec}");
    let why = rec["why"].as_str().filter(|s| !s.is_empty());
    assert!(why.is_some(), "{rec}");
    assert!(
        !o.stdout.contains(why.unwrap()),
        "the long why stays in log.jsonl, not on stdout\n{}",
        o.dbg()
    );
    assert_ne!(env.phase().as_deref(), Some("done"));
}

// ---- A2: another live driver -> silent stand-down

#[test]
fn a2_live_driver_for_this_project_stands_down_silently() {
    let env = env_with_work();
    env.lock_live_other();
    assert_silent(&env.run(false));
    assert!(
        env.f.calls().contains("\tlock\tstatus\t"),
        "silence must come from observing the driver (backlog lock status), not from not looking\n{}",
        env.f.calls()
    );
    assert_eq!(env.phase().as_deref(), Some("record_requested"), "no latch");
    assert!(
        env.statuses().iter().all(|(_, s)| s == "pending"),
        "standing down must not touch the run: {:?}",
        env.statuses()
    );
    assert!(
        env.log_lines().is_empty(),
        "a stand-down is not a bounded allow"
    );
}

#[test]
fn a2_stand_down_holds_on_reentry_too() {
    let env = env_with_work();
    env.lock_live_other();
    assert_silent(&env.run(false));
    assert_silent(&env.run(true));
}

#[test]
fn a2_liveness_is_asked_for_this_projects_root() {
    let env = env_with_work();
    env.run(false);
    let want = env.f.project.canonicalize().unwrap();
    let calls = env.f.calls();
    assert!(
        calls.lines().any(|l| l.starts_with("backlog\t")
            && l.contains("\tlock\tstatus\t--project\t")
            && l.ends_with(&want.to_string_lossy().to_string())),
        "expected `backlog lock status --project {}` in\n{calls}",
        want.display()
    );
}

#[test]
fn a2_control_no_driver_observed_blocks() {
    let env = env_with_work();
    env.lock_none();
    env.run(false).assert_block();
}

#[test]
fn a2_only_stale_registrations_are_not_a_live_driver() {
    let env = env_with_work();
    env.lock_raw(r#"{"kind":"driver-presence","stale":true,"drivers":[]}"#, 0);
    env.run(false).assert_block();
}

#[test]
fn a2_backlog_installed_nowhere_is_no_stand_down() {
    // The binary is absent from PATH and the plugin cache: an observation that
    // there is no driver registry, so the gate still judges the condukt run.
    let env = Env::without_backlog();
    env.write_phase("record_requested");
    env.pending(2);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

// ---- A4: an answer that could not be obtained

fn undetermined_answers() -> Vec<(&'static str, &'static str, i32)> {
    vec![
        ("nonzero exit", "", 1),
        ("garbage", "garbage not json\n", 0),
        ("empty", "", 0),
        (
            "undetermined object",
            r#"{"kind":"undetermined","undetermined":true,"reason":"registry unreadable"}"#,
            0,
        ),
        ("json that is not an object", "[1,2]\n", 0),
    ]
}

#[test]
fn a4_undetermined_liveness_blocks_on_the_first_stop() {
    for (_what, out, code) in undetermined_answers() {
        let env = env_with_work();
        env.lock_raw(out, code);
        let o = env.run(false);
        assert_visible_undetermined_block(&env, &o);
    }
}

#[test]
fn a4_undetermined_liveness_is_a_bounded_allow_on_reentry_and_logged() {
    for (_what, out, code) in undetermined_answers() {
        let env = env_with_work();
        env.lock_raw(out, code);
        assert_bounded_allow_logged(&env, &env.run(true));
    }
}

#[test]
fn a4_first_block_then_reentry_allow_is_one_chain() {
    let env = env_with_work();
    env.lock_raw("garbage not json\n", 0);
    assert_visible_undetermined_block(&env, &env.run(false));
    assert_bounded_allow_logged(&env, &env.run(true));
}

#[test]
fn a4_a_later_determined_answer_is_judged_again() {
    // The bounded allow is not a latch: once liveness can be determined, the
    // pending work blocks as usual.
    let env = env_with_work();
    env.lock_raw("garbage not json\n", 0);
    assert_bounded_allow_logged(&env, &env.run(true));
    env.lock_none();
    env.run(false).assert_block();
}

#[test]
fn a4_missing_session_id_blocks_first_and_is_a_bounded_allow_on_reentry() {
    let env = env_with_work();
    let mut payload = env.f.payload(false);
    payload.as_object_mut().unwrap().remove("session_id");
    let o = env.run_payload(payload, true, &[]);
    o.assert_block();

    let mut payload = env.f.payload(true);
    payload.as_object_mut().unwrap().remove("session_id");
    let o = env.run_payload(payload, true, &[]);
    assert_bounded_allow(&o);
    assert!(
        env.log_lines()
            .iter()
            .any(|r| r["event"] == "bounded_allow"),
        "the bounded allow must be recorded in {}",
        env.log_path().display()
    );
}

#[test]
fn a4_stop_hook_active_alone_does_not_excuse_a_determined_stand_down_answer() {
    // Control for the above: with a determined `none`, re-entry still blocks on
    // pending work (A1) — only an undetermined answer is bounded.
    let env = env_with_work();
    env.lock_none();
    env.run(true).assert_block();
    assert_eq!(env.log_lines().len(), 0);
}
