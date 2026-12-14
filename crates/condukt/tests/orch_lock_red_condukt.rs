// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests (orch-lock L1/L3/L4, condukt side): `condukt worktree merge` must
//! take the SHARED main-tree integration lock, wait for it (bounded), and fail
//! closed when it cannot get it.
//!
//! Written by the independent test author (CLAUDE.md §2(a)); implementation
//! is NOT part of this commit. Companion: crates/backlog/tests/orch_lock_red_backlog.rs
//! (same contract, `backlog add` side).
//!
//! # Fixed contract (identical in both files)
//!
//! Intended API, `harness_core::integration_lock` (one module, linked into
//! condukt AND backlog, so both contend the very same file):
//!
//! ```text
//! pub fn lock_path(any_checkout: &Path) -> PathBuf
//!     // = <git common dir>/harness-main-integration.lock
//!     // (primary tree's `.git`; identical from every linked worktree)
//! pub fn acquire(any_checkout: &Path, timeout: Duration)
//!     -> Result<IntegrationGuard, AcquireError>   // RAII; Err = NOT held
//! ```
//!
//! * Body: `harness_core::run_lock::LockInfo` JSON
//!   `{"pid":<u32>,"run_id":"<diag>","acquired_at":<unix secs>}`; live pid =
//!   HELD, dead pid = reaped (same protocol as run_lock).
//! * Wait bound: env `HARNESS_INTEGRATION_LOCK_TIMEOUT_MS` (default 120000).
//!   Timeout / unreadable lock state => non-zero exit, NOTHING merged, stderr
//!   contains `integration lock`.
//! * Held for the whole merge-into-primary critical section (trial merge,
//!   real merge, abort/cleanup). The existing per-state-dir
//!   `__repo_primary__.lock` (lock.rs) is a DIFFERENT file and does not
//!   satisfy this contract.
//! * A MERGE_HEAD present while the lock is FREE is a crashed integrator's
//!   leftover: refuse, never touch it.
//!
//! DOES NOT PROVE: the wait behaviour from a linked-worktree cwd (these run
//! from the primary tree, as the template test does), nor `wt cleanup`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn git(dir: &Path, args: &[&str]) -> Output {
    harness_core::git_env::scrub(&mut Command::new("git"))
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("spawn git")
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = git(dir, args);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn condukt(repo: &Path, home: &Path, args: &[&str]) -> Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args(args)
        .current_dir(repo)
        .env("HOME", home)
        .env("CLAUDE_CODE_SESSION_ID", "sess-no-task-trailer")
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CONDUKT_DISABLE")
        .output()
        .expect("spawn condukt")
}

/// Run state for `run` holding `task` at kind=chore.
///
/// Re-anchored per user ruling 2026-11-20 round 4 Q-A (backlog 7768aeaf,
/// spec condukt-merge-proof-contract-7768aeaf R5/R6): a merge of a branch
/// with a `conduktTask` record now reads the task's kind from run state, and
/// an absent run is `merge-proof-contract(undetermined-task)`. kind=chore is
/// outside the proof contract; the property this file guards is unchanged.
fn init_chore_run(repo: &Path, home: &Path, run: &str, task: &str) {
    let dec = home.join(format!("{run}.chore-decomposition.json"));
    std::fs::write(
        &dec,
        format!(r#"{{"goal":"g","tasks":[{{"id":"{task}","title":"t","kind":"chore"}}]}}"#),
    )
    .unwrap();
    let out = condukt(
        repo,
        home,
        &[
            "state",
            "init",
            "--run",
            run,
            "--file",
            dec.to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "fixture: state init {run} (kind=chore): {out:?}"
    );
}

struct Fixture {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    branch: String,
    tip: String,
}

/// Repo on `main`; a worktree branch (created via the CLI) holding one plain
/// commit with no `Condukt-Task` trailer.
fn setup() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "t@t.t"]);
    run_git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "init"]);
    init_chore_run(&repo, &home, "runA", "side");
    let out = condukt(
        &repo,
        &home,
        &[
            "worktree", "create", "--run", "runA", "--topic", "side", "--branch", "side",
        ],
    );
    assert!(out.status.success(), "worktree create: {out:?}");
    let wt = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
    let branch = run_git(&wt, &["branch", "--show-current"]);
    std::fs::write(wt.join("plain.txt"), "plain\n").unwrap();
    run_git(&wt, &["add", "plain.txt"]);
    run_git(&wt, &["commit", "-q", "-m", "plain commit without trailer"]);
    let tip = run_git(&wt, &["rev-parse", "HEAD"]);
    Fixture {
        _tmp: tmp,
        repo,
        home,
        branch,
        tip,
    }
}

#[allow(dead_code)]
fn merge(f: &Fixture, extra: &[&str]) -> (Output, String) {
    let mut args = vec!["worktree", "merge", "--branch", f.branch.as_str()];
    args.extend_from_slice(extra);
    let out = condukt(&f.repo, &f.home, &args);
    eprintln!(
        "merge {extra:?} exit={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let main_after = run_git(&f.repo, &["rev-parse", "main"]);
    (out, main_after)
}

const LOCK_NAME: &str = "harness-main-integration.lock";

struct Holder {
    child: std::process::Child,
    path: PathBuf,
}

impl Holder {
    fn release(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn hold_lock(repo: &Path) -> Holder {
    let child = Command::new("sleep").arg("300").spawn().unwrap();
    let path = repo.join(".git").join(LOCK_NAME);
    let body = format!(
        "{{\"pid\":{},\"run_id\":\"test-holder\",\"acquired_at\":{}}}",
        child.id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    );
    std::fs::write(&path, body).unwrap();
    Holder { child, path }
}

fn merge_with_env(f: &Fixture, timeout_ms: &str) -> Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args(["worktree", "merge", "--branch", f.branch.as_str()])
        .current_dir(&f.repo)
        .env("HOME", &f.home)
        .env("CLAUDE_CODE_SESSION_ID", "sess-no-task-trailer")
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env("HARNESS_INTEGRATION_LOCK_TIMEOUT_MS", timeout_ms)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CONDUKT_DISABLE")
        .output()
        .expect("spawn condukt")
}

/// Fail-closed ancestor probe (c0e6a812): `git merge-base --is-ancestor`
/// exits 0 (is ancestor) or 1 (is not). Any other exit (128 = unresolvable
/// ref, signal = None) is "cannot determine" and is returned as `None`;
/// callers must fail the test on it, never read it as "not merged".
fn is_ancestor_code(repo: &Path, rev: &str) -> Option<bool> {
    match git(repo, &["merge-base", "--is-ancestor", rev, "main"])
        .status
        .code()
    {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

fn tip_on_main(f: &Fixture) -> bool {
    is_ancestor_code(&f.repo, &f.tip)
        .expect("tip_on_main probe could not resolve (git exit not 0/1)")
}

#[test]
fn l1_merge_waits_for_lock_holder_then_succeeds() {
    let f = setup();
    let mut holder = hold_lock(&f.repo);
    let lock_file = holder.path.clone();
    let repo = f.repo.clone();
    let tip = f.tip.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        // At release time the branch tip must NOT yet be on main. Probe the
        // real tip sha (the branch is namespaced, so a literal `side` would
        // not resolve). Release the lock before asserting so a probe failure
        // does not leave the merge waiting.
        let probe = is_ancestor_code(&repo, &tip);
        let _ = std::fs::remove_file(&lock_file);
        probe
    });
    let started = std::time::Instant::now();
    let out = merge_with_env(&f, "30000");
    let waited = started.elapsed();
    let merged_early = t.join().unwrap().expect(
        "merged_early probe could not resolve the tip (git exit not 0/1): vacuous, fail closed",
    );
    holder.release();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !merged_early,
        "merge ran into main while another process held the integration lock"
    );
    assert!(
        waited >= std::time::Duration::from_secs(2),
        "merge must have waited for the holder; stderr={stderr}"
    );
    assert!(
        out.status.success(),
        "merge must succeed after release; stderr={stderr}"
    );
    assert!(tip_on_main(&f), "branch tip must be merged into main");
}

#[test]
fn l3_condukt_holds_the_shared_lock_file_during_the_merge() {
    let f = setup();
    // Diverge main so the real merge is a merge COMMIT and fires the hook.
    std::fs::write(f.repo.join("main_only.txt"), "m\n").unwrap();
    run_git(&f.repo, &["add", "main_only.txt"]);
    run_git(&f.repo, &["commit", "-q", "-m", "main moves on"]);
    let record = f.repo.join("lock-seen-during-merge.txt");
    let hook = f.repo.join(".git/hooks/pre-merge-commit");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\ncp \"{}/.git/{}\" \"{}\" 2>/dev/null\nexit 0\n",
            f.repo.display(),
            LOCK_NAME,
            record.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = merge_with_env(&f, "30000");
    assert!(
        out.status.success(),
        "fixture: merge must succeed; stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen = std::fs::read_to_string(&record).unwrap_or_default();
    assert!(
        seen.contains("\"pid\""),
        "the shared lock file (<git dir>/{LOCK_NAME}) must exist with LockInfo JSON while the merge commit is made; saw: {seen:?}"
    );
    assert!(
        !f.repo.join(".git").join(LOCK_NAME).exists(),
        "the lock must be released after the merge"
    );
}

#[test]
fn l4_merge_fails_closed_when_lock_not_acquired_within_timeout() {
    let f = setup();
    let mut holder = hold_lock(&f.repo);
    let before = run_git(&f.repo, &["rev-parse", "main"]);
    let out = merge_with_env(&f, "1000");
    let main_after = run_git(&f.repo, &["rev-parse", "main"]);
    holder.release();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        !out.status.success(),
        "must fail when the lock cannot be taken; stderr={stderr}"
    );
    assert!(
        stderr.contains("integration lock"),
        "stderr must name the integration lock: {stderr}"
    );
    assert_eq!(main_after, before, "nothing may be merged");
    assert!(!tip_on_main(&f));
}

#[test]
fn l4_merge_refuses_orphan_merge_head_when_no_lock_holder() {
    let f = setup();
    // Crashed integrator: a conflicting merge left in progress, no lock file.
    std::fs::write(f.repo.join("clash.txt"), "base\n").unwrap();
    run_git(&f.repo, &["add", "clash.txt"]);
    run_git(&f.repo, &["commit", "-q", "-m", "base clash"]);
    run_git(&f.repo, &["branch", "other"]);
    std::fs::write(f.repo.join("clash.txt"), "main side\n").unwrap();
    run_git(&f.repo, &["commit", "-q", "-am", "main side"]);
    run_git(&f.repo, &["checkout", "-q", "other"]);
    std::fs::write(f.repo.join("clash.txt"), "other side\n").unwrap();
    run_git(&f.repo, &["commit", "-q", "-am", "other side"]);
    run_git(&f.repo, &["checkout", "-q", "main"]);
    assert!(!git(&f.repo, &["merge", "--no-ff", "other"])
        .status
        .success());
    let merge_head = f.repo.join(".git/MERGE_HEAD");
    assert!(merge_head.exists(), "fixture: MERGE_HEAD must exist");
    let before = std::fs::read_to_string(&merge_head).unwrap();
    assert!(!f.repo.join(".git").join(LOCK_NAME).exists());

    let out = merge_with_env(&f, "1000");
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success(), "must refuse; stderr={stderr}");
    assert_eq!(
        std::fs::read_to_string(&merge_head).ok().as_deref(),
        Some(before.as_str()),
        "orphan MERGE_HEAD must be left untouched"
    );
    assert!(
        stderr.contains("integration lock"),
        "refusal must say the lock is free but a merge is in progress: {stderr}"
    );
    assert!(!tip_on_main(&f));
}
