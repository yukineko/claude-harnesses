// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-stopgate-bg R3 (spec `fde-stopgate-bg`, assumptions A1-A5): a P-driver or
//! P-condukt block stays a block while `background_tasks` is non-empty, and when
//! P-report and P-branch are BOTH advisory the output is ONE systemMessage.
//! Run: `cargo test -p fde --test stopgate_bg_r3_20261222`.
//!
//! DOES NOT PROVE: R1 on its own (P-branch advisory without a P-report block) and R2
//! (empty / non-array `background_tasks`, undeterminable ownership); R4 (the
//! `stop-advisory.jsonl` ledger rows, including A5's root union); R5 (README /
//! a-understand.md / SKILL.md / rulings.md prose and the 3-file version lockstep);
//! that the advisory text is worded well beyond the substrings asserted here; that a
//! condukt run with pending tasks is the only way P-condukt blocks (one fixture); the
//! A4 open question (whether finished tasks stay in the Stop payload).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)); RED is observed
//! before the implementation lands.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{code, show, Engagement, TEST_SESSION_ID};
use serde_json::{json, Value};
use stage3_p4_support::Outcome;
use stage3_p5_support::Env;

const BRANCH: &str = "session-562eca5f";

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn git");
    assert!(st.success(), "git {args:?} failed in {}", dir.display());
}

fn fnv_hex(s: &str) -> String {
    format!("{:016x}", harness_core::hash::fnv1a64(s.as_bytes()))
}

/// Ratified target (owner = TEST_SESSION_ID), R1 RED with the flag absent
/// (P-report: not done).
fn red_target() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));
    e
}

fn env_for(e: &Engagement) -> Env {
    let mut env = Env::for_session(TEST_SESSION_ID);
    env.f.state = e.state.path.clone();
    env.write_phase("continuing");
    env
}

/// Registered live driver with nothing left (P-driver: clean).
fn driver_has_no_work(env: &Env) {
    let f = &env.f;
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.refill_done();
    f.claims_empty();
    f.circuit_continue();
}

/// Condukt run finished (P-condukt: clean).
fn condukt_done(env: &Env) {
    env.write_run_state(json!([{"id": "t1", "status": "verified"}]));
}

/// A `session-562eca5f` worktree with one commit NOT merged into main, registered
/// as owned by the session the way scripts/session-worktree-init.py does.
fn owned_unmerged_branch(env: &Env) -> PathBuf {
    let f = &env.f;
    git(&f.project, &["init", "-b", "main"]);
    fs::write(f.project.join("a.txt"), "a\n").unwrap();
    git(&f.project, &["add", "a.txt"]);
    git(&f.project, &["commit", "-m", "init"]);
    let parent = f.root.join(".project-worktrees");
    fs::create_dir_all(&parent).unwrap();
    let wt = parent.join(BRANCH);
    git(
        &f.project,
        &[
            "worktree",
            "add",
            "-b",
            BRANCH,
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    fs::write(wt.join("work.txt"), "work\n").unwrap();
    git(&wt, &["add", "work.txt"]);
    git(&wt, &["commit", "-m", "work"]);
    let dir = f.home.join(".backlog/drivers/session-worktrees");
    fs::create_dir_all(&dir).unwrap();
    let now = stage3_p4_support::unix_now();
    let rec = json!({
        "session_id": f.session,
        "pid": std::process::id(),
        "project": wt.to_string_lossy(),
        "registered_at": now,
        "heartbeat_at": now,
    });
    fs::write(
        dir.join(format!("{}.driver", fnv_hex(&f.session))),
        rec.to_string(),
    )
    .unwrap();
    wt
}

fn tasks(n: usize) -> Value {
    Value::Array((0..n).map(|i| json!({"id": format!("bg{i}")})).collect())
}

fn stop_in(env: &Env, wt: &Path, bg: usize) -> Outcome {
    let mut p = env.f.payload(false);
    p["cwd"] = json!(wt.to_string_lossy());
    p["background_tasks"] = tasks(bg);
    env.run_payload(p, false, &[])
}

/// stdout must be exactly one JSON value.
fn one_json(o: &Outcome) -> Value {
    serde_json::from_str(o.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON value ({e})\n{}", o.dbg()))
}

fn assert_block_reason_is_not_advisory(o: &Outcome) {
    o.assert_exit0();
    let v = one_json(o);
    assert_eq!(v["decision"], "block", "must block\n{}", o.dbg());
    let reason = v["reason"].as_str().unwrap_or("");
    assert!(
        !reason.contains("advisory only"),
        "a block must not say \"advisory only\"\n{reason}"
    );
    assert!(
        !reason.contains("this stop is allowed"),
        "a block must not say \"this stop is allowed\"\n{reason}"
    );
}

// ---- P-driver stays a block

#[test]
fn p_driver_block_beats_bg_even_with_unmerged_owned_branch() {
    let e = red_target();
    let env = env_for(&e);
    let wt = owned_unmerged_branch(&env);
    env.f.live_with_task();
    let o = stop_in(&env, &wt, 2);
    o.assert_exit0();
    assert_eq!(one_json(&o)["decision"], "block", "{}", o.dbg());
}

#[test]
fn p_driver_block_reason_never_claims_advisory() {
    let e = red_target();
    let env = env_for(&e);
    let wt = owned_unmerged_branch(&env);
    env.f.live_with_task();
    assert_block_reason_is_not_advisory(&stop_in(&env, &wt, 1));
}

#[test]
fn p_driver_block_reason_never_claims_advisory_without_owned_branch() {
    let e = red_target();
    let env = env_for(&e);
    env.f.live_with_task();
    let p = {
        let mut p = env.f.payload(false);
        p["background_tasks"] = tasks(1);
        p
    };
    assert_block_reason_is_not_advisory(&env.run_payload(p, false, &[]));
}

// ---- P-condukt stays a block (A2)

#[test]
fn p_condukt_block_reason_never_claims_advisory() {
    let e = red_target();
    let env = env_for(&e);
    let wt = owned_unmerged_branch(&env);
    driver_has_no_work(&env);
    env.pending(2);
    assert_block_reason_is_not_advisory(&stop_in(&env, &wt, 1));
}

#[test]
fn p_condukt_block_reason_never_claims_advisory_without_owned_branch() {
    let e = red_target();
    let env = env_for(&e);
    driver_has_no_work(&env);
    env.pending(2);
    let p = {
        let mut p = env.f.payload(false);
        p["background_tasks"] = tasks(1);
        p
    };
    assert_block_reason_is_not_advisory(&env.run_payload(p, false, &[]));
}

// ---- P-report + P-branch both advisory: ONE systemMessage

#[test]
fn report_and_branch_both_advisory_is_one_system_message() {
    let e = red_target();
    let env = env_for(&e);
    let wt = owned_unmerged_branch(&env);
    driver_has_no_work(&env);
    condukt_done(&env);
    let o = stop_in(&env, &wt, 1);
    o.assert_exit0();
    let v = one_json(&o);
    assert!(
        v.get("decision").is_none(),
        "no decision key when both are advisory\n{}",
        o.dbg()
    );
    let msg = v["systemMessage"].as_str().unwrap_or("");
    let root = e.root().to_str().unwrap();
    assert!(
        msg.contains(root),
        "names the not-done target root {root}\n{msg}"
    );
    assert!(
        msg.contains("未完了") || msg.contains("not done"),
        "says the target is not done\n{msg}"
    );
    assert!(
        msg.contains(BRANCH),
        "names the owned branch {BRANCH}\n{msg}"
    );
    assert!(
        msg.contains("merge"),
        "says a merge into main is still needed\n{msg}"
    );
}
