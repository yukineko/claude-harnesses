// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Regression guard for spec `fde-stopgate-bg` R2 (kind = "guard"): the P-branch
//! block, the undeterminable-ownership handling and the user-stop AllowSilent
//! are unchanged when `background_tasks` is NOT an array with >= 1 element (and,
//! for undeterminable ownership / user stop, regardless of `background_tasks`).
//!
//! These tests PASS on the current implementation (a guard, not a RED test).
//! Run: `cargo test -p fde --test stopgate_bg_r2_guard_20261222`.
//!
//! DOES NOT PROVE:
//! * R1 (the advisory downgrade for >= 1 background task) -- that is a RED test
//!   elsewhere; nothing here exercises a branch that becomes advisory;
//! * R3 (P-driver / P-report combination), R4 (the `stop-advisory.jsonl` ledger);
//! * behaviour with several owned branches, a real `session-master` queue, or a
//!   real Claude Code Stop payload (only the shapes written below are tried;
//!   whether Claude Code leaves finished tasks in `background_tasks` is unchecked);
//! * the exact wording of the block reason beyond containing the branch name,
//!   or of the undetermined systemMessage beyond what
//!   `stage3_p4_support::assert_undetermined_allow` checks;
//! * that "branch unreadable" is exercised through every possible git failure
//!   (only a detached HEAD, and `refs/heads/main` renamed away, are tried);
//! * that the user-stop transcript shape is the only one the gate accepts (one
//!   real-shaped human prompt line is used).
//!
//! A mutation check (inverting one assert and observing the failure) is done by
//! hand by the author, not by a gate.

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

fn fnv_hex(s: &str) -> String {
    format!("{:016x}", harness_core::hash::fnv1a64(s.as_bytes()))
}

fn record_path(f: &Fixture) -> PathBuf {
    f.home
        .join(".backlog/drivers/session-worktrees")
        .join(format!("{}.driver", fnv_hex(SID)))
}

/// Project repo on `main` plus an owned, registered `session-a1b2c3d4` worktree
/// with one commit that is NOT merged into main.
fn owned_unmerged() -> (Fixture, PathBuf) {
    let f = Fixture::for_session(SID);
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
    let now = unix_now();
    let rec = json!({
        "session_id": SID,
        "pid": std::process::id(),
        "project": wt.to_string_lossy(),
        "registered_at": now,
        "heartbeat_at": now,
    });
    fs::write(record_path(&f), rec.to_string()).unwrap();
    (f, wt)
}

/// `bg`: None = no `background_tasks` key.
fn run(f: &Fixture, wt: &Path, active: bool, bg: Option<Value>) -> Outcome {
    let mut p = f.payload(active);
    p["cwd"] = json!(wt.to_string_lossy());
    if let Some(v) = bg {
        p["background_tasks"] = v;
    }
    f.run_with_payload(&p)
}

fn one_task() -> Value {
    json!([{"id": "t0"}])
}

fn assert_blocks_naming_branch(o: &Outcome, what: &str) {
    o.assert_exit0();
    assert!(o.blocked(), "{what}: must block\n{}", o.dbg());
    assert!(
        o.reason().contains(BRANCH),
        "{what}: the reason must name {BRANCH}\n{}",
        o.dbg()
    );
}

fn assert_no_decision_key(o: &Outcome, what: &str) {
    o.assert_exit0();
    let has = o.json().is_some_and(|v| v.get("decision").is_some());
    assert!(!has, "{what}: must carry no decision key\n{}", o.dbg());
}

// ------------------------------------------------ acceptance 1: non-array bg

fn block_with(bg: Option<Value>, what: &str) {
    let (f, wt) = owned_unmerged();
    let o = run(&f, &wt, false, bg);
    assert_blocks_naming_branch(&o, what);
}

#[test]
fn r2_empty_array_background_tasks_blocks() {
    block_with(Some(json!([])), "background_tasks = []");
}

#[test]
fn r2_missing_background_tasks_blocks() {
    block_with(None, "no background_tasks key");
}

#[test]
fn r2_string_background_tasks_blocks() {
    block_with(Some(json!("1")), "background_tasks = \"1\"");
}

#[test]
fn r2_number_background_tasks_blocks() {
    block_with(Some(json!(3)), "background_tasks = 3");
}

#[test]
fn r2_null_background_tasks_blocks() {
    block_with(Some(Value::Null), "background_tasks = null");
}

#[test]
fn r2_object_background_tasks_blocks() {
    block_with(Some(json!({"id": "t0"})), "background_tasks = {object}");
}

// ------------------------------------- acceptance 2/3: corrupt driver record

#[test]
fn r2_corrupt_record_blocks_with_background_tasks_when_not_active() {
    let (f, wt) = owned_unmerged();
    fs::write(record_path(&f), "{ this is not json").unwrap();
    let o = run(&f, &wt, false, Some(one_task()));
    o.assert_exit0();
    assert!(
        o.blocked(),
        "unparseable record + 1 background task + stop_hook_active=false must block\n{}",
        o.dbg()
    );
}

#[test]
fn r2_corrupt_record_reentry_is_undetermined_allow_regardless_of_background() {
    for bg in [None, Some(json!([])), Some(one_task())] {
        let (f, wt) = owned_unmerged();
        fs::write(record_path(&f), "{ this is not json").unwrap();
        let o = run(&f, &wt, true, bg.clone());
        assert_no_decision_key(&o, &format!("corrupt record, active, bg={bg:?}"));
        let m = o.system_message();
        assert!(
            m.contains("could not determine") && m.contains(BRANCH),
            "corrupt record, active, bg={bg:?}: systemMessage must state it could not determine ownership and name {BRANCH}\n{}",
            o.dbg()
        );
    }
}

// ----------------------------- acceptance 4: branch / main unreadable

#[test]
fn r2_detached_head_blocks_with_background_tasks_when_not_active() {
    let (f, wt) = owned_unmerged();
    git(&wt, &["checkout", "--detach"]);
    let o = run(&f, &wt, false, Some(one_task()));
    o.assert_exit0();
    assert!(
        o.blocked(),
        "detached HEAD + 1 background task + stop_hook_active=false must block\n{}",
        o.dbg()
    );
}

#[test]
fn r2_unresolvable_main_blocks_with_background_tasks_when_not_active() {
    let (f, wt) = owned_unmerged();
    git(&f.project, &["branch", "-m", "main", "trunk"]);
    let o = run(&f, &wt, false, Some(one_task()));
    o.assert_exit0();
    assert!(
        o.blocked(),
        "refs/heads/main unresolvable + 1 background task + stop_hook_active=false must block\n{}",
        o.dbg()
    );
}

// ------------------------------------------------- acceptance 5: user stop

#[test]
fn r2_user_stop_adds_nothing_with_or_without_background_tasks() {
    for bg in [None, Some(one_task())] {
        let (f, wt) = owned_unmerged();
        let line = json!({
            "type": "user",
            "isSidechain": false,
            "userType": "external",
            "permissionMode": "default",
            "turnOrigin": "human",
            "origin": { "kind": "human" },
            "promptSource": "typed",
            "message": { "role": "user", "content": "止めて" }
        });
        fs::write(&f.transcript, format!("{line}\n")).unwrap();
        let o = run(&f, &wt, false, bg.clone());
        assert_no_decision_key(&o, &format!("user stop, bg={bg:?}"));
        assert!(
            !o.stdout.contains(BRANCH),
            "user stop, bg={bg:?}: P-branch must add nothing to the output\n{}",
            o.dbg()
        );
    }
}
