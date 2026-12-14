#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (p2, 2026-12-12): in `orch_lock_red_condukt.rs`,
//! `l1_merge_waits_for_lock_holder_then_succeeds` computes
//! `merged_early = git merge-base --is-ancestor side main` (the literal ref
//! `side`) and asserts `!merged_early`. But the fixture's branch is the
//! namespaced name printed by `git branch --show-current` in the worktree
//! (`condukt/<run>/side`), so the ref `side` does not exist, git exits 128, and
//! `.status.success()` is false regardless of whether the merge ran early: the
//! assertion can never fail (vacuous).
//!
//! This test rebuilds the same fixture and observes that probe: a meaningful
//! probe must resolve (exit 0 or 1), never 128.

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
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn condukt(repo: &Path, home: &Path, args: &[&str]) -> Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args(args)
        .current_dir(repo)
        .env("HOME", home)
        .env("CLAUDE_CODE_SESSION_ID", "sess-vacuous")
        .env("CONDUKT_DEFAULT_BRANCH", "main")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CONDUKT_DISABLE")
        .output()
        .expect("spawn condukt")
}

#[test]
fn merged_early_probe_ref_exists_in_the_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let repo: PathBuf = tmp.path().join("repo");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "t@t.t"]);
    run_git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "init"]);
    let dec = home.join("runA.chore-decomposition.json");
    std::fs::write(
        &dec,
        r#"{"goal":"g","tasks":[{"id":"side","title":"t","kind":"chore"}]}"#,
    )
    .unwrap();
    let out = condukt(
        &repo,
        &home,
        &[
            "state",
            "init",
            "--run",
            "runA",
            "--file",
            dec.to_str().unwrap(),
        ],
    );
    assert!(out.status.success(), "state init: {out:?}");
    let out = condukt(
        &repo,
        &home,
        &[
            "worktree", "create", "--run", "runA", "--topic", "side", "--branch", "side",
        ],
    );
    assert!(out.status.success(), "worktree create: {out:?}");
    let wt = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
    std::fs::write(wt.join("plain.txt"), "plain\n").unwrap();
    run_git(&wt, &["add", "plain.txt"]);
    run_git(&wt, &["commit", "-q", "-m", "side commit"]);
    let tip = run_git(&wt, &["rev-parse", "HEAD"]);

    // Fixed probe (as in l1): the real tip sha, never the literal `side`.
    let probe = git(&repo, &["merge-base", "--is-ancestor", &tip, "main"]);
    let code = probe.status.code();
    assert_eq!(
        code,
        Some(1),
        "the merged_early probe must resolve and report not-merged (exit 1), got {code:?}: {}",
        String::from_utf8_lossy(&probe.stderr)
    );
    // And the old literal ref is indeed unresolvable (why it was vacuous).
    let old = git(&repo, &["merge-base", "--is-ancestor", "side", "main"]);
    assert_eq!(
        old.status.code(),
        Some(128),
        "literal `side` unexpectedly resolves"
    );
}
