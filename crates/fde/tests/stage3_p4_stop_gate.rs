// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 4 (docs/DESIGN-fde-stage3-flow-integration.md, F1/F2): the
//! predicate P-driver of `fde stop-gate`, ported from `flow stop-gate`.
//!
//! Source of every test below: `crates/flow/tests/stop_gate.rs` (same test
//! names and same assertions; only the invocation changed from `flow stop-gate`
//! to `fde stop-gate`, and the stubs are located through the shared fixture in
//! `stage3_p4_support`). User ruling 2026-11-21: a registered /flow driver
//! session must not stop while work remains; the only legitimate stop reason is
//! the condukt circuit breaker. Undeterminable is a visible allow containing
//! "UNCHECKED" (ruling 2026-12-08).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//!
//! Adaptations (meaning kept):
//! - the block reason must tell the driver to continue the loop: flow's
//!   assertion `contains("flow")` is kept as "contains `flow` or `fde:loop`"
//!   because the design (D-5) keeps the `flow-<S>` run id while the skill is
//!   renamed `/fde:loop` (piece 13);
//! - the plugin-wiring tests of flow (hooks.json registers `flow stop-gate`)
//!   are not ported: fde's own Stop wiring is piece 1's.
//!
//! Tests that already pass before P-driver exists (no driver registered ->
//! allow, a non-driver session never invokes a stub) are listed in the report
//! of the piece; every other test needs P-driver.

mod stage3_p4_support;

use std::fs;

use serde_json::json;
use stage3_p4_support::*;

fn assert_claim_answer_blocks(out: &str, code: i32) {
    let f = Fixture::new();
    f.live_with_task_claim_unset();
    f.is_claimed(out, code);
    let o = f.run(false);
    o.assert_block();
    assert!(
        f.calls().contains("is-claimed"),
        "is-claimed must have been consulted; calls:\n{}",
        f.calls()
    );
}

// ---- 1, 2: not a driver ----------------------------------------------------

#[test]
fn not_a_driver_no_registry_allows_without_invoking_tools() {
    let f = Fixture::new();
    // Even with work present, a non-driver session is not gated.
    f.status_live(SESSION);
    f.next_task();
    f.claims_empty();
    f.circuit_continue();
    let o = f.run(false);
    o.assert_allow();
    assert!(
        f.calls().is_empty(),
        "no stub may be invoked for a non-driver session; calls:\n{}",
        f.calls()
    );
}

#[test]
fn only_another_sessions_registration_allows_without_invoking_tools() {
    let f = Fixture::new();
    f.register(OTHER_SESSION);
    f.status_live(OTHER_SESSION);
    f.next_task();
    f.claims_empty();
    f.circuit_continue();
    let o = f.run(false);
    o.assert_allow();
    assert!(
        f.calls().is_empty(),
        "no stub may be invoked when only another session is registered; calls:\n{}",
        f.calls()
    );
}

// ---- 3, 7: live driver with pending work -----------------------------------

#[test]
fn live_driver_with_pending_task_blocks_and_says_what_to_do() {
    let f = Fixture::new();
    f.live_with_task();
    let o = f.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(
        r.contains(TASK_ID) || r.contains(TASK_TITLE),
        "reason must name the pending task (id or title)\n{}",
        o.dbg()
    );
    assert!(
        r.contains("flow") || r.contains("fde:loop"),
        "reason must tell the driver to continue the loop (/flow or /fde:loop)\n{}",
        o.dbg()
    );
    assert!(
        r.contains("circuit") || r.contains("unregister"),
        "reason must name the legitimate ways out (circuit breaker / unregister)\n{}",
        o.dbg()
    );
}

#[test]
fn live_driver_with_pending_task_blocks_on_reentry_too() {
    // stop_hook_active=true with a determined "work remains" must still block:
    // the bounded allow is only for cannot-determine.
    let f = Fixture::new();
    f.live_with_task();
    f.run(false).assert_block();
    f.run(true).assert_block();
}

#[test]
fn circuit_check_is_invoked_with_flow_run_session_and_no_compaction_axis() {
    let f = Fixture::new();
    f.live_with_task();
    let o = f.run(false);
    o.assert_block();
    let calls = f.calls();
    let circuit: Vec<Vec<&str>> = calls
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|cols| {
            cols.first() == Some(&"condukt")
                && cols.get(2) == Some(&"circuit")
                && cols.get(3) == Some(&"check")
        })
        .collect();
    assert!(
        !circuit.is_empty(),
        "condukt circuit check must be called; calls:\n{calls}"
    );
    let run_id = format!("flow-{SESSION}");
    for argv in &circuit {
        let args = &argv[2..];
        let has_pair = |flag: &str, val: &str| {
            args.windows(2).any(|w| w[0] == flag && w[1] == val)
                || args.iter().any(|a| *a == format!("{flag}={val}"))
        };
        assert!(
            has_pair("--run", &run_id),
            "missing --run {run_id}: {args:?}"
        );
        assert!(
            has_pair("--session", SESSION),
            "missing --session {SESSION}: {args:?}"
        );
        assert!(
            args.contains(&"--no-compaction-axis"),
            "missing --no-compaction-axis: {args:?}"
        );
    }
}

// ---- backlog e1e8c632: pending task claimed by another run -----------------
//
// Only `condukt state is-claimed --hashkey H` exit 0 + "claimed": true + a
// non-empty holder_run != flow-<SESSION> excludes the pending task. Every
// other answer must block.

#[test]
fn pending_task_claimed_by_other_run_allows() {
    let f = Fixture::new();
    f.live_with_task_claim_unset();
    f.is_claimed_by("run-20261121-000000-1");
    f.run(false).assert_allow();
}

#[test]
fn is_claimed_is_called_with_the_pending_tasks_hashkey() {
    let f = Fixture::new();
    f.live_with_task_claim_unset();
    f.is_claimed_by("run-20261121-000000-1");
    f.run(false).assert_allow();
    let calls = f.calls();
    let hk = format!("hk-{TASK_ID}");
    let found = calls
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|c| {
            c.first() == Some(&"condukt")
                && c.get(2) == Some(&"state")
                && c.get(3) == Some(&"is-claimed")
        })
        .any(|c| {
            let args = &c[2..];
            args.windows(2).any(|w| w[0] == "--hashkey" && w[1] == hk)
                || args.iter().any(|a| *a == format!("--hashkey={hk}"))
        });
    assert!(
        found,
        "condukt state is-claimed --hashkey {hk} must be called; calls:\n{calls}"
    );
}

#[test]
fn pending_task_without_hashkey_blocks() {
    let f = Fixture::new();
    f.live_with_task_claim_unset();
    f.next_task_no_hashkey();
    // Even a "claimed by other" answer must not exclude a task that cannot be
    // looked up by hashkey.
    f.is_claimed_by("run-20261121-000000-1");
    f.run(false).assert_block();
}

#[test]
fn pending_task_unclaimed_blocks() {
    assert_claim_answer_blocks("{\"claimed\": false}\n", 1);
}

#[test]
fn pending_task_claimed_by_own_flow_run_blocks() {
    let out = json!({"claimed": true, "holder_run": format!("flow-{SESSION}")});
    assert_claim_answer_blocks(&format!("{out}\n"), 0);
}

#[test]
fn is_claimed_exit_2_blocks() {
    let out = json!({"claimed": true, "holder_run": "run-other"});
    assert_claim_answer_blocks(&format!("{out}\n"), 2);
}

#[test]
fn is_claimed_exit_3_blocks() {
    let out = json!({"claimed": true, "holder_run": "run-other"});
    assert_claim_answer_blocks(&format!("{out}\n"), 3);
}

#[test]
fn is_claimed_exit0_holder_null_blocks() {
    assert_claim_answer_blocks("{\"claimed\": true, \"holder_run\": null}\n", 0);
}

#[test]
fn is_claimed_exit0_holder_missing_blocks() {
    assert_claim_answer_blocks("{\"claimed\": true}\n", 0);
}

#[test]
fn is_claimed_exit0_holder_empty_blocks() {
    assert_claim_answer_blocks("{\"claimed\": true, \"holder_run\": \"\"}\n", 0);
}

#[test]
fn is_claimed_exit0_claimed_false_blocks() {
    assert_claim_answer_blocks("{\"claimed\": false, \"holder_run\": \"run-other\"}\n", 0);
}

#[test]
fn is_claimed_exit1_claimed_true_blocks() {
    assert_claim_answer_blocks("{\"claimed\": true, \"holder_run\": \"run-other\"}\n", 1);
}

#[test]
fn is_claimed_garbage_stdout_blocks() {
    assert_claim_answer_blocks("{not json at all\n", 0);
}

#[test]
fn is_claimed_empty_stdout_blocks() {
    assert_claim_answer_blocks("", 0);
}

// ---- 4, 5: claims ------------------------------------------------------------

#[test]
fn live_driver_no_pending_but_own_flow_claim_blocks() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.next_none();
    f.refill_done();
    let now = unix_now();
    f.claims_json(json!({
        format!("hk-{TASK_ID}"): {
            "run_id": format!("flow-{SESSION}"),
            "session_id": SESSION,
            "pid": std::process::id(),
            "claimed_at": now,
            "heartbeat_at": now,
        }
    }));
    f.circuit_continue();
    f.run(false).assert_block();
}

#[test]
fn live_driver_no_pending_and_only_other_runs_claims_allows() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.next_none();
    f.refill_done();
    let now = unix_now();
    f.claims_json(json!({
        "hk-zzz": {
            "run_id": "run-20261121-000000-1",
            "session_id": OTHER_SESSION,
            "pid": 1,
            "claimed_at": now,
            "heartbeat_at": now,
        },
        "crates/foo/src/lib.rs": {
            "run_id": format!("flow-{OTHER_SESSION}"),
            "session_id": OTHER_SESSION,
            "pid": 1,
            "claimed_at": now,
            "heartbeat_at": now,
        }
    }));
    f.circuit_continue();
    f.run(false).assert_allow();
}

// ---- 6: circuit trip is the only way out -----------------------------------

#[test]
fn pending_work_but_circuit_tripped_allows_with_system_message() {
    let f = Fixture::new();
    f.live_with_task();
    f.circuit_trip();
    let o = f.run(false);
    o.assert_allow();
    assert!(
        o.system_message().to_lowercase().contains("circuit"),
        "systemMessage must mention the circuit trip\n{}",
        o.dbg()
    );
}

// ---- 8: stale self-registration ----------------------------------------------
//
// Ruling 2026-12-20 (user: 「明示的にとめてもらわない限りとまらなくていい」; commit
// 767017a27): a STALE registration of the stopping session is judged exactly like a
// live one -- the stopping session is alive, staleness reaps dead sessions. Before
// that ruling a stale registration allowed (test `stale_registration_allows`, whose
// premise the ruling overturned). With work remaining it blocks; with none it allows.

#[test]
fn stale_registration_with_pending_task_blocks() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_stale(SESSION);
    f.next_task();
    f.claims_empty();
    f.is_claimed_unclaimed();
    f.circuit_continue();
    let o = f.run(false);
    o.assert_block();
    let reason = o.reason();
    assert!(
        reason.contains(TASK_ID) && reason.contains(TASK_TITLE),
        "block reason must name the pending task; got: {reason}"
    );
    assert!(
        !reason.contains("could not be determined"),
        "block must be for the pending task, not an undetermined claim; got: {reason}"
    );
}

#[test]
fn stale_registration_without_remaining_work_allows() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_stale(SESSION);
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
    f.run(false).assert_allow();
}

// ---- 9: undetermined, bounded ------------------------------------------------

#[test]
fn backlog_next_unjudgeable_allows_unchecked_on_every_stop() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.next_unjudgeable();
    f.claims_empty();
    f.circuit_continue();
    // Ruling 2026-12-08: undetermined never blocks, first stop or re-entry.
    assert_undetermined_allow(&f.run(false));
    assert_undetermined_allow(&f.run(true));
}

#[test]
fn claims_exit_nonzero_allows_unchecked() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.next_none();
    f.refill_done();
    f.set("claims", "", 3);
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn driver_status_undetermined_allows_unchecked() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_undetermined();
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn driver_status_nonzero_exit_allows_unchecked() {
    let f = Fixture::new();
    f.register(SESSION);
    f.set("driver_status", "", 2);
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn backlog_next_garbage_output_allows_unchecked() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.set("next", "{not json at all\n", 0);
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn claims_garbage_output_allows_unchecked() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.next_none();
    f.refill_done();
    f.set("claims", "<<garbage>>\n", 0);
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

// ---- 10: circuit abnormal ----------------------------------------------------

#[test]
fn circuit_abnormal_exit_with_pending_work_allows_unchecked() {
    let f = Fixture::new();
    f.live_with_task();
    f.set("circuit", "", 2);
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn circuit_garbage_output_with_pending_work_allows_unchecked() {
    let f = Fixture::new();
    f.live_with_task();
    f.set("circuit", "%%% not json %%%\n", 0);
    assert_undetermined_allow(&f.run(false));
}

// ---- 11: a determined outcome resets the bounded state ------------------------

#[test]
fn determined_block_is_unaffected_by_earlier_undetermined_allow() {
    let f = Fixture::new();
    f.register(SESSION);
    f.status_live(SESSION);
    f.next_unjudgeable();
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));

    // Now everything is determinable and work exists: re-entry must BLOCK,
    // not take the bounded allow left over from the undetermined stop.
    f.next_task();
    // Determined, not merely undetermined-by-absence: the task is unclaimed.
    f.is_claimed_unclaimed();
    let determined = f.run(true);
    determined.assert_block();
    assert!(
        determined.reason().contains(TASK_ID) || determined.reason().contains(TASK_TITLE),
        "determined block must name the task\n{}",
        determined.dbg()
    );

    // A later undetermined stop still allows (unchecked), never blocks.
    f.next_unjudgeable();
    assert_undetermined_allow(&f.run(true));
}

// ---- 12: unreadable driver record ----------------------------------------------

#[test]
fn driver_record_is_a_directory_allows_unchecked() {
    let f = Fixture::new();
    fs::create_dir_all(f.driver_path(SESSION)).unwrap();
    f.status_live(SESSION);
    f.next_task();
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}

#[test]
fn driver_record_garbage_json_allows_unchecked() {
    let f = Fixture::new();
    fs::create_dir_all(f.drivers_bucket()).unwrap();
    fs::write(f.driver_path(SESSION), "{{{ definitely not json").unwrap();
    f.status_live(SESSION);
    f.next_task();
    f.claims_empty();
    f.circuit_continue();
    assert_undetermined_allow(&f.run(false));
}
