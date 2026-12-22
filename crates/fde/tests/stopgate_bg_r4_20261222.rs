// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-stopgate-bg R4 (+ assumptions A1, A5; user ruling 2026-12-22): rows are appended to
//! `<state dir>/stop-advisory.jsonl` only when the stop's FINAL output is an advisory (not a
//! block); an append failure turns the stop into a block.
//!
//! * a stop whose final output is a P-driver block, a P-branch undeterminable block, or a
//!   P-condukt block leaves the ledger line count unchanged, even with an unfinished target and
//!   `background_tasks` >= 1;
//! * unfinished target + owned unmerged branch + bg >= 1 + non-block output: one row per
//!   unfinished target (A5: union with the owned worktree path, the same path counts once);
//! * no unfinished target, only the P-branch advisory: one row whose `root` is the owned
//!   worktree path, counted by `fde report` of that worktree ("advisory stops while background
//!   tasks ran"); an append failure (a directory named `stop-advisory.jsonl`) blocks;
//! * the ledger is `<state dir>/stop-advisory.jsonl`, one JSON object per line with `root`.
//!
//! Run: `cargo test -p fde --test stopgate_bg_r4_20261222`.
//!
//! DOES NOT PROVE: R1-R3 (advisory vs block by payload shape, covered by stopgate_bg_r1/r2/r3
//! and t14_r1); the docs/SKILL/rulings prose items of the spec; several unfinished targets at
//! once (only one unfinished target is built here); that a P-report block (no background
//! tasks) leaves the ledger alone; the exact message text; the ledger row format beyond
//! `root`; that an unregistered owned worktree is invisible in every `fde report` (A5, not
//! asserted); behaviour when the same stop is a waived P-condukt block.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{code, parse_resolved, show, stdout, Engagement, TEST_SESSION_ID};
use serde_json::{json, Value};
use stage3_p4_support::{Fixture, Outcome};
use stage3_p5_support::Env;

const LEDGER: &str = "stop-advisory.jsonl";
const BRANCH: &str = "session-fde-test"; // `session-<id8>` of TEST_SESSION_ID ("fde-test-session")

// ---- git / ownership fixtures (copied from stop_until_goal.rs)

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

fn register_worktree(f: &Fixture, sid: &str, wt: &Path) {
    let dir = f.home.join(".backlog/drivers/session-worktrees");
    fs::create_dir_all(&dir).unwrap();
    let now = stage3_p4_support::unix_now();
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

/// A separate `session-fde-test` worktree of the fixture project with one unmerged commit,
/// registered for TEST_SESSION_ID.
fn separate_owned_worktree(f: &Fixture) -> PathBuf {
    init_repo(f);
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
    register_worktree(f, TEST_SESSION_ID, &wt);
    fs::canonicalize(&wt).unwrap()
}

/// Turn the engagement's own repo into the owned unmerged `session-fde-test` branch
/// (main stays behind) and register it for TEST_SESSION_ID. Returns the repo root.
fn branch_in_target_repo(e: &Engagement, f: &Fixture) -> PathBuf {
    let root = e.root().to_path_buf();
    git(&root, &["branch", "-M", "main"]);
    git(&root, &["checkout", "-q", "-b", BRANCH]);
    fs::write(root.join("work.txt"), "work\n").unwrap();
    git(&root, &["add", "work.txt"]);
    git(&root, &["commit", "-m", "work"]);
    register_worktree(f, TEST_SESSION_ID, &root);
    root
}

// ---- engagement fixtures

fn flag(e: &Engagement) -> PathBuf {
    e.spec_dir.path.join("flag-R1")
}

fn red(e: &Engagement) {
    let cmd = format!("test -f {}", flag(e).to_str().unwrap());
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&out), Some(0), "RED R1: {}", show(&out));
}

fn green(e: &Engagement) {
    fs::write(flag(e), b"x").unwrap();
    let cmd = format!("test -f {}", flag(e).to_str().unwrap());
    let out = e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&out), Some(0), "GREEN R1: {}", show(&out));
}

/// Ratified, RED recorded: an unfinished target owned by TEST_SESSION_ID.
fn red_target() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    red(&e);
    e
}

/// A fixture that shares the engagement's state dir (so the stop sees its targets).
fn fixture_for(e: &Engagement) -> Fixture {
    let mut f = Fixture::for_session(TEST_SESSION_ID);
    f.state = e.state.path.clone();
    f
}

fn bg(mut p: Value, n: usize) -> Value {
    let tasks: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("bg{i}"), "type": "shell", "status": "running"}))
        .collect();
    p["background_tasks"] = json!(tasks);
    p
}

fn payload_in(f: &Fixture, cwd: &Path, n: usize) -> Value {
    let mut p = f.payload(false);
    p["cwd"] = json!(cwd.to_string_lossy());
    bg(p, n)
}

// ---- ledger helpers

fn ledger_path(state: &Path) -> PathBuf {
    state.join(LEDGER)
}

fn ledger_lines(state: &Path) -> Vec<Value> {
    fs::read_to_string(ledger_path(state))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("ledger line not JSON ({e}): {l}"))
        })
        .collect()
}

fn roots(state: &Path) -> Vec<String> {
    ledger_lines(state)
        .iter()
        .map(|v| v["root"].as_str().unwrap_or("<no root>").to_owned())
        .collect()
}

fn block_ledger_with_directory(state: &Path) {
    let p = ledger_path(state);
    if p.exists() {
        fs::remove_file(&p).unwrap();
    }
    fs::create_dir(&p).unwrap();
}

fn assert_block(o: &Outcome) {
    o.assert_exit0();
    assert!(o.blocked(), "the final output must be a block\n{}", o.dbg());
}

fn assert_advisory(o: &Outcome) {
    o.assert_exit0();
    let v = o
        .json()
        .unwrap_or_else(|| panic!("stdout must carry a JSON object\n{}", o.dbg()));
    assert!(
        v.get("decision").is_none(),
        "advisory means no decision key: {v}\n{}",
        o.dbg()
    );
    assert!(v.get("systemMessage").is_some(), "systemMessage: {v}");
}

// ---- R4 acceptance 1-3: blocked final output leaves the ledger alone

#[test]
fn r4_p_driver_block_does_not_write_the_ledger() {
    let e = red_target();
    let f = fixture_for(&e);
    f.live_with_task();
    let o = f.run_with_payload(&bg(f.payload(false), 2));
    assert_block(&o);
    assert_eq!(
        ledger_lines(&e.state.path).len(),
        0,
        "a P-driver block must not leave advisory rows\n{}",
        o.dbg()
    );
}

#[test]
fn r4_p_branch_undeterminable_block_does_not_write_the_ledger() {
    let e = red_target();
    let f = fixture_for(&e);
    let wt = separate_owned_worktree(&f);
    // Break the worktree: its `.git` pointer names a gitdir that is gone (ownership undeterminable).
    fs::write(wt.join(".git"), "gitdir: /nonexistent/gitdir\n").unwrap();
    let o = f.run_with_payload(&payload_in(&f, &wt, 2));
    assert_block(&o);
    assert!(
        o.reason().contains("判定不能"),
        "the block is the P-branch undeterminable one\n{}",
        o.dbg()
    );
    assert_eq!(
        ledger_lines(&e.state.path).len(),
        0,
        "an undeterminable P-branch block must not leave advisory rows\n{}",
        o.dbg()
    );
}

#[test]
fn r4_p_condukt_block_does_not_write_the_ledger() {
    let e = red_target();
    let mut env = Env::for_session(TEST_SESSION_ID);
    env.f.state = e.state.path.clone();
    env.write_phase("continuing");
    env.pending(2);
    let p = bg(env.f.payload(false), 2);
    let o = env.run_payload(p, false, &[]);
    assert_block(&o);
    assert!(
        o.reason().contains("/condukt"),
        "the block is the P-condukt one\n{}",
        o.dbg()
    );
    assert_eq!(
        ledger_lines(&e.state.path).len(),
        0,
        "a P-condukt block must not leave advisory rows\n{}",
        o.dbg()
    );
}

// ---- R4 acceptance 4-5 (+ A5): unfinished target + unmerged owned branch

#[test]
fn r4_unfinished_target_and_unmerged_branch_one_row_for_the_target() {
    let e = red_target();
    let f = fixture_for(&e);
    let wt = separate_owned_worktree(&f);
    let o = f.run_with_payload(&payload_in(&f, &wt, 2));
    assert_advisory(&o);
    let target_root = e.root().to_str().unwrap().to_owned();
    let n = roots(&e.state.path)
        .iter()
        .filter(|r| **r == target_root)
        .count();
    assert_eq!(
        n,
        1,
        "exactly one row for the unfinished target {target_root}: {:?}\n{}",
        roots(&e.state.path),
        o.dbg()
    );
}

#[test]
fn r4_a5_union_of_target_root_and_owned_worktree_distinct_paths() {
    let e = red_target();
    let f = fixture_for(&e);
    let wt = separate_owned_worktree(&f);
    let o = f.run_with_payload(&payload_in(&f, &wt, 2));
    assert_advisory(&o);
    let mut got = roots(&e.state.path);
    got.sort();
    let mut want = vec![
        e.root().to_str().unwrap().to_owned(),
        wt.to_str().unwrap().to_owned(),
    ];
    want.sort();
    assert_eq!(got, want, "A5: one row per root in the union\n{}", o.dbg());
}

#[test]
fn r4_a5_same_path_counts_once() {
    let e = red_target();
    let f = fixture_for(&e);
    let root = branch_in_target_repo(&e, &f);
    let o = f.run_with_payload(&payload_in(&f, &root, 2));
    assert_advisory(&o);
    assert_eq!(
        roots(&e.state.path),
        vec![root.to_str().unwrap().to_owned()],
        "A5: target root == owned worktree path -> exactly one row\n{}",
        o.dbg()
    );
}

#[test]
fn r4_ledger_append_failure_blocks_with_unfinished_target_and_branch() {
    let e = red_target();
    let f = fixture_for(&e);
    let wt = separate_owned_worktree(&f);
    block_ledger_with_directory(&e.state.path);
    let o = f.run_with_payload(&payload_in(&f, &wt, 2));
    assert_block(&o);
}

// ---- R4 acceptance 6-7 (+ A1): no unfinished target, P-branch advisory only

/// A completed target whose repo is the owned unmerged session branch.
fn done_target_on_branch() -> (Engagement, Fixture, PathBuf) {
    let e = Engagement::ratified(&[("R1", "first")]);
    let f = fixture_for(&e);
    let root = branch_in_target_repo(&e, &f);
    red(&e);
    green(&e);
    let rep = e.fde(&["report"]);
    assert_eq!(
        code(&rep),
        Some(0),
        "precondition: no unfinished target: {}",
        show(&rep)
    );
    (e, f, root)
}

#[test]
fn r4_p_branch_only_advisory_appends_one_row_for_the_worktree() {
    let (e, f, root) = done_target_on_branch();
    let o = f.run_with_payload(&payload_in(&f, &root, 2));
    assert_advisory(&o);
    let lines = ledger_lines(&e.state.path);
    assert_eq!(
        roots(&e.state.path),
        vec![root.to_str().unwrap().to_owned()],
        "one row rooted at the owned worktree (A1)\n{}",
        o.dbg()
    );
    assert_eq!(lines[0]["background_tasks"], json!(2), "row: {}", lines[0]);
    assert_eq!(
        lines[0]["session"],
        json!(TEST_SESSION_ID),
        "row: {}",
        lines[0]
    );
    assert!(lines[0].get("ts_unix").is_some(), "row: {}", lines[0]);
}

#[test]
fn r4_p_branch_only_advisory_is_counted_by_fde_report() {
    let (e, f, root) = done_target_on_branch();
    let (resolved, _key) = parse_resolved(&e.fde(&["resolve"]));
    assert_eq!(resolved, root, "the worktree is the target");
    let o = f.run_with_payload(&payload_in(&f, &root, 2));
    assert_advisory(&o);
    let r = e.fde_in(&root, &["report"]);
    let text = format!("{}{}", stdout(&r), String::from_utf8_lossy(&r.stderr));
    assert!(
        text.contains("advisory stops while background tasks ran: 1"),
        "fde report counts the P-branch-only advisory: {text}"
    );
}

#[test]
fn r4_p_branch_only_advisory_append_failure_blocks() {
    let (e, f, root) = done_target_on_branch();
    block_ledger_with_directory(&e.state.path);
    let o = f.run_with_payload(&payload_in(&f, &root, 2));
    assert_block(&o);
}
