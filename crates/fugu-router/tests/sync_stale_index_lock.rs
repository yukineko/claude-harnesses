#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (observed 2026-12-07, fugu-router 0.1.83, rev 54a4c93e0).
//!
//! Real-world observation: every SessionEnd `fugu-router sync` failed for 5
//! days with only
//!
//!     fugu-router: git add of .gitattributes failed
//!
//! The actual cause was a 0-byte `~/.fugu-router/record-repo/.git/index.lock`
//! left behind on 2026-12-02 14:30 (no git process alive). git's own stderr
//! ("Unable to create '.../index.lock': File exists") names the cause and the
//! file to look at, but `sync` discards it: `main.rs` ensures only on
//! `add_attrs.status.success()` and drops `add_attrs.stderr`. The failure is
//! therefore visible (non-zero, notice in the prompt hook) but undiagnosable;
//! nobody could tell what to fix.
//!
//! Contract pinned here: when the git subprocess fails, the surfaced error
//! carries git's stderr, so the lock file is named.
//!
//! Every spawned binary gets HOME = a scratch dir; the real store is untouched.

use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_fugu-router");

fn git(dir: &Path, args: &[&str]) {
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fr-stalelock-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sync(home: &Path) -> std::process::Output {
    harness_core::git_env::scrub(&mut Command::new(EXE))
        .args(["sync"])
        .env("HOME", home)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap()
}

#[test]
#[ignore = "RED(stale index.lock makes sync fail without git's stderr; undiagnosable)"]
fn sync_failure_from_a_stale_index_lock_names_the_lock() {
    let root = scratch("lock");
    let home = root.join("home");
    let seed = root.join("seed");
    let remote = root.join("remote.git");
    std::fs::create_dir_all(&seed).unwrap();
    std::fs::create_dir_all(home.join(".fugu-router")).unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    std::fs::write(seed.join("episodes.jsonl"), "{\"task\":\"seed\"}\n").unwrap();
    git(&seed, &["add", "episodes.jsonl"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    git(
        &root,
        &[
            "clone",
            "-q",
            "--bare",
            seed.to_str().unwrap(),
            "remote.git",
        ],
    );
    std::fs::write(
        home.join(".fugu-router").join("config.toml"),
        format!("sync_repo = \"{}\"\n", remote.to_str().unwrap()),
    )
    .unwrap();

    // First sync clones the record repo; it must work, else the fixture is wrong.
    let first = sync(&home);
    assert!(
        first.status.success(),
        "control: initial sync must succeed. stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let record = home.join(".fugu-router").join("record-repo");
    assert!(record.join(".git").exists(), "control: record repo cloned");

    // Simulate the crashed-git leftover and a pending .gitattributes change.
    std::fs::write(record.join(".git").join("index.lock"), "").unwrap();
    let _ = std::fs::remove_file(record.join(".gitattributes"));

    let out = sync(&home);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // Control: it does fail (a stale lock is not silently ignored).
    assert!(
        !out.status.success(),
        "control: sync must fail on the lock. {all}"
    );
    assert!(
        all.contains("index.lock"),
        "sync failed but the surfaced error does not name the cause. git said \
         \"Unable to create '.../index.lock': File exists\" and sync dropped it. \
         Output was:\n{all}"
    );
}
