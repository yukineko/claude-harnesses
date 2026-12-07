#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (observed 2026-12-07, fugu-router 0.1.83, rev 54a4c93e0).
//!
//! Real-world observation: the SessionEnd hook reported
//!
//!     the last merge harvest failed: replacing
//!     /home/hiroyuki_nakayama/.fugu-router/harvest-cursor.json:
//!     No such file or directory (os error 2)
//!
//! Code read: `harvest::save_cursor` writes `harvest-cursor.json.tmp`, a name
//! shared by every process, then renames it over the cursor. Several sessions
//! end around the same time (one SessionEnd hook each, all with the same
//! HOME), so process A's `rename(tmp, cursor)` can consume the tmp file that
//! process B just wrote, and B's rename fails with ENOENT — exactly the
//! reported error. (The load/modify/save of the cursor is also unlocked, so
//! the loser can lose its additions.)
//!
//! Contract pinned here: concurrent `fugu-router harvest` runs against one
//! HOME must all succeed. Stress test (N processes x several rounds); the
//! race is real but timing-dependent, so a pass is weak evidence while a FAIL
//! is conclusive.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_fugu-router");

fn git_at(dir: &Path, ts: u64, args: &[&str]) {
    let d = format!("@{ts} +0000");
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", &d)
        .env("GIT_COMMITTER_DATE", &d)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn repo_with_merges(root: &Path, n: usize) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let t0 = now() - 20 * 86_400;
    git_at(&repo, t0, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("base.txt"), "base").unwrap();
    git_at(&repo, t0, &["add", "-A"]);
    git_at(&repo, t0, &["commit", "-q", "-m", "base"]);
    for i in 0..n {
        let ts = t0 + 100 * (i as u64 + 1);
        let b = format!("b{i}");
        git_at(&repo, ts, &["checkout", "-q", "-b", &b, "main"]);
        std::fs::write(repo.join(format!("f{i}.txt")), format!("{i}")).unwrap();
        git_at(&repo, ts, &["add", "-A"]);
        git_at(
            &repo,
            ts,
            &[
                "commit",
                "-q",
                "-m",
                &format!("work {i}\n\nCo-Authored-By: Claude Opus 4 <noreply@anthropic.com>"),
            ],
        );
        git_at(&repo, ts, &["checkout", "-q", "main"]);
        git_at(
            &repo,
            ts,
            &["merge", "-q", "--no-ff", "-m", &format!("Merge {b}"), &b],
        );
    }
    repo
}

#[test]
#[ignore = "RED(d24e51a8): harvest-cursor.json.tmp is a fixed shared name; concurrent harvests fail with ENOENT on rename"]
fn concurrent_harvests_on_one_home_all_succeed() {
    let mut failures: Vec<String> = Vec::new();
    for round in 0..10 {
        let root =
            std::env::temp_dir().join(format!("fr-harvest-conc-{}-{round}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".fugu-router")).unwrap();
        let repo = repo_with_merges(&root, 8);
        let kids: Vec<_> = (0..8)
            .map(|_| {
                harness_core::git_env::scrub(&mut Command::new(EXE))
                    .current_dir(&repo)
                    .arg("harvest")
                    .env("HOME", &home)
                    .env_remove("FUGU_ROUTER_MODE")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for k in kids {
            let o = k.wait_with_output().unwrap();
            if !o.status.success() {
                failures.push(format!(
                    "round {round}: exit {:?} stderr: {}",
                    o.status.code(),
                    String::from_utf8_lossy(&o.stderr)
                ));
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    assert!(
        failures.is_empty(),
        "{} concurrent harvest run(s) failed, e.g.:\n{}",
        failures.len(),
        failures
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
