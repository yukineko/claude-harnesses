#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (p2, 2026-12-12): `worktree::resolve_merge` (worktree.rs) takes
//! only `lock::acquire_repo_primary`, NOT the cross-tool main-tree integration
//! lock (`lock::acquire_merge_locks` / `harness_core::integration_lock`) that
//! `worktree::merge` holds. It completes a merge onto the default branch in
//! the shared primary tree, so it must wait for / refuse on a held integration
//! lock exactly like `merge`.
//!
//! Observation: with the integration lock held by a live foreign pid and a 1s
//! wait bound, `condukt worktree resolve-merge` must fail naming the
//! integration lock. Actual: it never touches the lock and fails immediately on
//! the (bogus) conflict id with "no merge-conflict entry".

use std::path::Path;
use std::process::{Command, Output};

const LOCK_NAME: &str = "harness-main-integration.lock";

fn git(dir: &Path, args: &[&str]) {
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("spawn git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn resolve_merge(repo: &Path, home: &Path) -> Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args(["worktree", "resolve-merge", "--id", "no-such-conflict"])
        .current_dir(repo)
        .env("HOME", home)
        .env("CLAUDE_CODE_SESSION_ID", "sess-resolve-lock")
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env("HARNESS_INTEGRATION_LOCK_TIMEOUT_MS", "1000")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CONDUKT_DISABLE")
        .output()
        .expect("spawn condukt")
}

#[test]
#[ignore = "RED(f7f110f4): resolve-merge does not take the main-tree integration lock"]
fn resolve_merge_waits_on_the_main_tree_integration_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@t.t"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    // A live foreign holder of the integration lock.
    let mut holder = Command::new("sleep").arg("300").spawn().unwrap();
    let lock = repo.join(".git").join(LOCK_NAME);
    std::fs::write(
        &lock,
        format!(
            "{{\"pid\":{},\"run_id\":\"test-holder\",\"acquired_at\":{}}}",
            holder.id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        ),
    )
    .unwrap();

    let out = resolve_merge(&repo, &home);
    let _ = holder.kill();
    let _ = holder.wait();
    let _ = std::fs::remove_file(&lock);

    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success(), "must fail; stderr={stderr}");
    assert!(
        stderr.contains("integration lock"),
        "resolve-merge must take the integration lock (and name it when it cannot); stderr={stderr}"
    );
}
