// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-stopgate-bg R1 (user ruling 2026-12-22: 「background が 1 件以上なら P-branch も
//! systemMessage の通知にする。作業が終われば従来どおり block。判定不能は今までどおり block」).
//!
//! When the session owns a branch not merged into main, no P-report / P-driver /
//! P-condukt block applies, and the Stop payload's `background_tasks` is an array
//! with >= 1 element, `fde stop-gate` exits 0 and prints JSON with a `systemMessage`
//! and NO `decision` key. The message names the branch and says `merge` is still
//! needed. Run: `cargo test -p fde --test stopgate_bg_r1_20261222`.
//!
//! DOES NOT PROVE: that the block is kept with an empty/absent/non-array
//! `background_tasks` (R2); that an undeterminable ownership still blocks with
//! background tasks (R3); that the advisory is recorded in stop-advisory.jsonl
//! or shown by `fde report` (R4); that P-report / P-driver / P-condukt behave
//! under background_tasks (their absence is the fixture precondition here);
//! behaviour with several owned branches; docs / version lockstep (R5).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod stage3_p4_support;

use serde_json::{json, Value};
use stage3_p4_support::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SID: &str = "a1b2c3d4-0000-4000-8000-000000000001";
const BRANCH: &str = "session-a1b2c3d4";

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

fn init_repo(f: &Fixture) {
    git(&f.project, &["init", "-b", "main"]);
    fs::write(f.project.join("a.txt"), "a\n").unwrap();
    git(&f.project, &["add", "a.txt"]);
    git(&f.project, &["commit", "-m", "init"]);
}

fn fnv_hex(s: &str) -> String {
    format!("{:016x}", harness_core::hash::fnv1a64(s.as_bytes()))
}

/// A `session-<id8>` worktree with one commit NOT merged into main, registered
/// for `sid` the way scripts/session-worktree-init.py does.
fn owned_branch(f: &Fixture, sid: &str, branch: &str) -> PathBuf {
    let wt_parent = f.root.join(".project-worktrees");
    fs::create_dir_all(&wt_parent).unwrap();
    let wt = wt_parent.join(branch);
    git(
        &f.project,
        &[
            "worktree",
            "add",
            "-b",
            branch,
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    fs::write(wt.join("work.txt"), format!("work of {branch}\n")).unwrap();
    git(&wt, &["add", "work.txt"]);
    git(&wt, &["commit", "-m", "work"]);
    register_worktree(f, sid, &wt);
    wt
}

fn register_worktree(f: &Fixture, sid: &str, wt: &Path) {
    let dir = f.home.join(".backlog/drivers/session-worktrees");
    fs::create_dir_all(&dir).unwrap();
    let now = unix_now();
    let rec = json!({
        "session_id": sid,
        "pid": std::process::id(),
        "project": wt.to_string_lossy(),
        "registered_at": now,
        "heartbeat_at": now,
    });
    fs::write(
        dir.join(format!("{}.driver", fnv_hex(sid))),
        rec.to_string(),
    )
    .unwrap();
}

fn bg_payload(f: &Fixture, wt: &Path, active: bool, n: usize) -> Value {
    let mut p = f.payload(active);
    p["cwd"] = json!(wt.to_string_lossy());
    let tasks: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("bg{i}"), "type": "shell", "status": "running"}))
        .collect();
    p["background_tasks"] = json!(tasks);
    p
}

fn check(n: usize, active: bool) {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let wt = owned_branch(&f, SID, BRANCH);
    let o = f.run_with_payload(&bg_payload(&f, &wt, active, n));
    o.assert_exit0();
    let v = o
        .json()
        .unwrap_or_else(|| panic!("stdout must carry a JSON object\n{}", o.dbg()));
    assert!(
        v.get("decision").is_none(),
        "background_tasks={n} stop_hook_active={active}: no decision key allowed, got {v}\n{}",
        o.dbg()
    );
    let msg = v
        .get("systemMessage")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("systemMessage required: {v}\n{}", o.dbg()));
    assert!(msg.contains(BRANCH), "message names the branch: {msg}");
    assert!(
        msg.contains("merge"),
        "message says merge is still needed: {msg}"
    );
}

#[test]
fn r1_one_background_task_first_stop_is_advisory() {
    check(1, false);
}

#[test]
fn r1_one_background_task_reentry_is_advisory() {
    check(1, true);
}

#[test]
fn r1_two_background_tasks_first_stop_is_advisory() {
    check(2, false);
}

#[test]
fn r1_two_background_tasks_reentry_is_advisory() {
    check(2, true);
}
