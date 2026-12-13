// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 5 (A1): P-condukt blocks while the condukt run of this project
//! has pending work, with progress-based continuation
//! (docs/DESIGN-fde-stage3-flow-integration.md, autoflow's Stop path).
//!
//! Ports the meaning of `crates/autoflow/tests/{hook_contract,
//! mark_running_on_escalation, runstate_roundtrip_drops_fields_20261107,
//! runstate_lock_contention_20261108, backlog_1eae7cb9}.rs` to
//! `fde stop-gate`. Paths and env names are autoflow's (D-5); see
//! `stage3_p5_support`.
//!
//! "This session's condukt run" is, as in autoflow, the latest
//! `run-*.json` of the project the hook's cwd belongs to (keyed by the MAIN
//! worktree root). The set that counts as pending is `pending` and `failed`
//! tasks, plus `running` tasks whose `updated_at` is older than 2 hours
//! (interrupted workers, swept back to pending).
//!
//! Not pinned: the exact wording of a block reason beyond the substrings below
//! (`/condukt`, `N 件`, task ids, and the stalled-progress phrases that
//! autoflow's own tests pin).

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;
use std::process::Command;

use serde_json::json;
use stage3_p5_support::*;

/// Continuing session with 2 pending tasks `t1` (pending) and `t2` (failed).
fn stalled_env(prev: Option<u32>, streak: u32) -> Env {
    let env = Env::new();
    env.write_run_state(json!([
        {"id": "t1", "status": "pending"},
        {"id": "t2", "status": "failed"}
    ]));
    env.write_continuing(prev, streak);
    env
}

fn now() -> i64 {
    unix_now()
}

#[test]
fn a1_pending_blocks_and_names_condukt_count_and_tasks() {
    let env = Env::new();
    env.write_phase("continuing");
    env.pending(3);
    let o = env.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(
        r.contains("/condukt"),
        "reason tells to run /condukt\n{}",
        o.dbg()
    );
    assert!(
        r.contains("3 件"),
        "reason carries the pending count\n{}",
        o.dbg()
    );
    for id in ["t1", "t2", "t3"] {
        assert!(r.contains(id), "reason lists task {id}\n{}", o.dbg());
    }
    assert_eq!(env.phase().as_deref(), Some("continuing"));
}

#[test]
fn a1_pending_blocks_on_reentry_too() {
    // A determined "work remains" is not bounded by stop_hook_active; only an
    // undetermined observation is (A4).
    let env = Env::new();
    env.write_phase("continuing");
    env.pending(2);
    env.run(false).assert_block();
    // The first block marked the tasks fresh `running` (a silent allow on its
    // own); re-establish pending work so re-entry sees a determined block. A
    // DIFFERENT pending set (3, not 2) is a new finding: the repeat ledger
    // (user ruling 2026-09-18) waives only an identical second block, which
    // backlog_20261214_p_condukt_repeat_waiver.rs pins.
    env.pending(3);
    env.run(true).assert_block();
}

/// Clear the repeat ledger so each Stop below is judged as a first
/// occurrence. This test pins the no-progress state machine, not the
/// repeat waiver (pinned in backlog_20261214_p_condukt_repeat_waiver.rs);
/// autoflow's own tests isolate the ledger the same way (hook_contract.rs:7-10).
fn clear_repeat_ledger(env: &Env) {
    let dir = env.home().join(".claude").join("harness-state");
    match fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("cannot clear repeat ledger {}: {e}", dir.display()),
    }
}

#[test]
fn a1_failed_tasks_count_as_pending() {
    let env = Env::new();
    env.write_phase("continuing");
    env.write_run_state(json!([
        {"id": "ok1", "status": "verified"},
        {"id": "bad1", "status": "failed"}
    ]));
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("bad1"), "{}", o.dbg());
    assert!(!o.reason().contains("ok1"), "{}", o.dbg());
}

#[test]
fn a1_idle_with_enough_activity_enters_continuation_and_blocks() {
    // No session state at all = Idle. Default thresholds: 2 turns, 3 tool events.
    let env = Env::new();
    env.write_metrics(2, 3);
    env.pending(3);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
    assert!(
        !o.reason().contains("session-insights:record"),
        "the /record demand was discarded (2026-12-08)\n{}",
        o.dbg()
    );
    assert_eq!(env.phase().as_deref(), Some("continuing"));
}

#[test]
fn a1_idle_below_default_thresholds_allows_silently() {
    for (turns, tools) in [(1, 3), (2, 2), (0, 0)] {
        let env = Env::new();
        env.write_metrics(turns, tools);
        env.pending(2);
        assert_silent(&env.run(false));
    }
    // No metrics file at all.
    let env = Env::new();
    env.pending(2);
    assert_silent(&env.run(false));
}

#[test]
fn a1_config_thresholds_move_the_idle_boundary() {
    let env = Env::new();
    env.write_metrics(2, 3);
    env.pending(2);
    env.write_config("min_turns = 5\n");
    assert_silent(&env.run(false));

    let env = Env::new();
    env.write_metrics(2, 3);
    env.pending(2);
    env.write_config("min_tool_events = 10\n");
    assert_silent(&env.run(false));

    let env = Env::new();
    env.write_metrics(1, 3);
    env.pending(2);
    env.write_config("min_turns = 1\n");
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#[test]
fn a1_shrinking_pending_set_keeps_continuing_without_escalating() {
    let env = Env::new();
    env.write_phase("continuing");
    for n in [5usize, 4, 3, 2, 1] {
        env.pending(n);
        let o = env.run(false);
        o.assert_block();
        assert!(
            !o.reason().contains("進捗が止まっています"),
            "progress was made at {n} pending; no escalation\n{}",
            o.dbg()
        );
        assert!(o.reason().contains(&format!("{n} 件")), "{}", o.dbg());
    }
}

#[test]
fn a1_third_consecutive_no_progress_stop_escalates_visibly() {
    let env = Env::new();
    env.write_continuing(Some(2), 0);
    for n in 1..=2 {
        env.pending(2);
        clear_repeat_ledger(&env);
        let o = env.run(false);
        o.assert_block();
        assert!(
            !o.reason().contains("進捗が止まっています"),
            "no-progress stop {n} must not escalate yet\n{}",
            o.dbg()
        );
        assert!(o.reason().contains("/condukt"), "{}", o.dbg());
    }
    env.pending(2);
    clear_repeat_ledger(&env);
    let o = env.run(false);
    o.assert_block();
    assert!(
        o.reason().contains("進捗が止まっています"),
        "third no-progress stop escalates\n{}",
        o.dbg()
    );
    assert!(o.reason().contains("3 回連続"), "{}", o.dbg());
}

#[test]
fn a1_stuck_threshold_comes_from_config() {
    let env = Env::new();
    env.write_continuing(Some(2), 0);
    env.write_config("stuck_threshold = 1\n");
    env.pending(2);
    let o = env.run(false);
    o.assert_block();
    assert!(
        o.reason().contains("進捗が止まっています"),
        "stuck_threshold = 1 escalates on the first no-progress stop\n{}",
        o.dbg()
    );
}

#[test]
fn a1_escalation_wording_depends_on_autonomy() {
    let run = |auto: &str| {
        let env = stalled_env(Some(2), 2);
        let o = env.run_env(false, &[("HARNESS_AUTONOMOUS", auto)]);
        o.assert_block();
        o.reason()
    };
    let on = run("1");
    let off = run("0");
    assert!(on.contains("自律継続中"), "autonomous: {on}");
    assert!(!on.contains("ユーザーに確認"), "autonomous: {on}");
    assert!(off.contains("ユーザーに確認"), "non-autonomous: {off}");
    assert!(!off.contains("自律継続中"), "non-autonomous: {off}");
}

#[test]
fn a1_all_tasks_done_allows_silently_and_latches_done() {
    let env = Env::new();
    env.write_phase("continuing");
    env.write_run_state(json!([{"id": "t1", "status": "verified"}]));
    assert_silent(&env.run(false));
    assert_eq!(env.phase().as_deref(), Some("done"));

    // `done` is a latch: new pending work later in the same session is silent.
    env.pending(2);
    assert_silent(&env.run(false));
}

#[test]
fn a1_no_condukt_run_for_the_project_is_an_observed_empty_set() {
    // condukt was never run here: an observation (the directory does not
    // exist), not an unreadable state.
    let env = Env::new();
    env.write_phase("continuing");
    assert_silent(&env.run(false));
    assert_eq!(env.phase().as_deref(), Some("done"));
}

#[test]
fn a1_stale_running_task_is_swept_back_to_pending_and_blocks() {
    let env = Env::new();
    env.write_phase("continuing");
    env.write_run_state(json!([
        {"id": "stale1", "status": "running", "updated_at": now() - 8000}
    ]));
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("stale1"), "{}", o.dbg());
}

#[test]
fn a1_fresh_running_task_is_somebodys_work_and_does_not_block() {
    let env = Env::new();
    env.write_phase("continuing");
    env.write_run_state(json!([
        {"id": "live1", "status": "running", "updated_at": now() - 60}
    ]));
    assert_silent(&env.run(false));
}

// ---- mark_running (autoflow tests/mark_running_on_escalation.rs)

#[test]
fn a1_routine_continue_marks_pending_tasks_running() {
    let env = stalled_env(Some(3), 0); // prev 3 > current 2: progress
    env.run(false).assert_block();
    assert!(
        env.statuses().iter().all(|(_, s)| s == "running"),
        "{:?}",
        env.statuses()
    );
}

#[test]
fn a1_first_observation_marks_running() {
    let env = stalled_env(None, 0);
    env.run(false).assert_block();
    assert!(env.statuses().iter().all(|(_, s)| s == "running"));
}

#[test]
fn a1_escalating_stop_does_not_re_mark_tasks_running() {
    // Marking a stalled run `running` would launder a failed task and invite a
    // second worker onto the same worktree.
    let env = stalled_env(Some(2), 2);
    let o = env.run(false);
    o.assert_block();
    assert!(
        o.reason().contains("進捗が止まっています"),
        "control: this must be the stuck escalation\n{}",
        o.dbg()
    );
    assert_eq!(
        env.statuses(),
        vec![
            ("t1".to_string(), "pending".to_string()),
            ("t2".to_string(), "failed".to_string())
        ]
    );
}

#[test]
fn a1_the_stop_after_an_escalation_marks_running_again() {
    let env = stalled_env(Some(2), 2);
    env.run(false).assert_block(); // escalates, statuses untouched
    assert!(env.statuses().iter().all(|(_, s)| s != "running"));
    // The escalation reset the streak, so this one is a routine continue.
    env.run(false).assert_block();
    assert!(
        env.statuses().iter().all(|(_, s)| s == "running"),
        "{:?}",
        env.statuses()
    );
}

// ---- run-state write-back fidelity and locking

#[test]
fn a1_write_back_preserves_fields_the_hook_does_not_own() {
    let env = Env::new();
    env.write_phase("continuing");
    let seeded = json!({
        "run_id": "run-20260101-000000-1",
        "goal": "g",
        "paused": true,
        "terminal_label": null,
        "tasks": [{
            "id": "t1", "status": "pending", "updated_at": null,
            "worktree": "/w", "branch": "b", "agent_id": "af4b", "model": "sonnet",
            "cost_usd": 1.5, "fp_oracle_valid": true, "verifier_model": "haiku",
            "started_at": 1794020000
        }]
    });
    fs::create_dir_all(env.run_dir()).unwrap();
    fs::write(
        env.run_path(),
        serde_json::to_string_pretty(&seeded).unwrap(),
    )
    .unwrap();
    env.run(false).assert_block();

    let after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(env.run_path()).unwrap()).unwrap();
    assert_eq!(
        after["tasks"][0]["status"], "running",
        "control: it flipped"
    );
    for k in ["paused", "terminal_label", "goal", "run_id"] {
        assert_eq!(after[k], seeded[k], "run-level field {k} was dropped");
    }
    for k in [
        "worktree",
        "branch",
        "agent_id",
        "model",
        "cost_usd",
        "fp_oracle_valid",
        "verifier_model",
        "started_at",
    ] {
        assert_eq!(
            after["tasks"][0][k], seeded["tasks"][0][k],
            "task field {k} was dropped by the write-back"
        );
    }
}

fn contention_env() -> (Env, Vec<u8>) {
    let env = Env::new();
    env.write_phase("continuing");
    env.pending(1);
    let before = fs::read(env.run_path()).unwrap();
    (env, before)
}

fn assert_refused(env: &Env, before: &[u8], o: &Outcome) {
    assert_eq!(
        fs::read(env.run_path()).unwrap(),
        before,
        "run file must stay byte-identical while the lock is held\n{}",
        o.dbg()
    );
    assert!(
        o.stderr.contains("NOT written (fail closed)"),
        "stderr must report the refused write\n{}",
        o.dbg()
    );
}

#[test]
fn a1_write_back_is_refused_while_condukts_run_lock_is_held() {
    let (env, before) = contention_env();
    let lock = harness_core::run_lock::lock_path(&env.run_dir(), "run-20260101-000000-1");
    let guard = harness_core::run_lock::acquire(lock.clone(), harness_core::run_lock::DEADLINE)
        .expect("test acquires the lock first");
    let o = env.run(false);
    assert_refused(&env, &before, &o);
    assert!(
        o.stderr.contains(&lock.display().to_string()),
        "stderr names the contended lock\n{}",
        o.dbg()
    );
    assert!(lock.exists(), "the holder's lock must not be stolen");
    drop(guard);
}

#[test]
fn a1_write_back_happens_when_no_lock_is_held() {
    let (env, _) = contention_env();
    let o = env.run(false);
    assert_eq!(
        env.statuses(),
        vec![("t1".to_string(), "running".to_string())]
    );
    assert!(!o.stderr.contains("NOT written"), "{}", o.dbg());
}

// ---- worktree keying (backlog 1eae7cb9)

fn git(cwd: &std::path::Path, args: &[&str]) {
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(cwd)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The project dir is the main worktree; the condukt run is keyed by it.
fn worktree_env() -> (Env, std::path::PathBuf) {
    let env = Env::new();
    let main = env.f.project.clone();
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let linked = env.f.root.join("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    env.write_phase("continuing");
    env.pending(1);
    (env, linked)
}

fn payload_at(env: &Env, cwd: &std::path::Path) -> serde_json::Value {
    let mut p = env.f.payload(false);
    p["cwd"] = json!(cwd.to_string_lossy());
    p
}

#[test]
fn a1_control_from_the_main_tree_the_run_is_seen() {
    let (env, _linked) = worktree_env();
    let main = env.f.project.clone();
    let o = env.run_in(&main, payload_at(&env, &main), false, &[]);
    o.assert_block();
    assert_eq!(env.statuses()[0].1, "running", "{}", o.dbg());
}

#[test]
fn a1_from_a_linked_worktree_the_same_run_is_seen() {
    // condukt keys a run by the MAIN worktree root; the hook must look there,
    // not under the linked checkout's own key.
    let (env, linked) = worktree_env();
    let o = env.run_in(&linked, payload_at(&env, &linked), false, &[]);
    o.assert_block();
    assert!(o.reason().contains("t1"), "{}", o.dbg());
    assert_eq!(env.statuses()[0].1, "running", "{}", o.dbg());
}

// ---- side effect: the violation ledger (ViolationSource::Autoflow, D-5)

fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

#[test]
fn a1_a_pending_block_is_recorded_in_the_overwatch_violation_ledger() {
    let env = Env::new();
    env.write_phase("continuing");
    env.pending(2);
    env.run(false).assert_block();
    let mut files = Vec::new();
    walk(&env.f.home.join(".overwatch"), &mut files);
    let hit = files.iter().any(|p| {
        p.file_name().is_some_and(|n| n == "violations.jsonl")
            && fs::read_to_string(p)
                .unwrap_or_default()
                .contains("autoflow:condukt-pending")
    });
    assert!(
        hit,
        "expected an `autoflow:condukt-pending` event in a violations.jsonl under ~/.overwatch; found {files:?}"
    );
}
