#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests (orch-lock L2/L3/L4, backlog side): `backlog add` must take the
//! SHARED main-tree integration lock before it merges the ledger row into the
//! primary tree, and must WAIT for it instead of failing on a foreign MERGE_HEAD.
//!
//! Written by the independent test author (CLAUDE.md §2(a)); implementation
//! is NOT part of this commit.
//!
//! # Fixed contract (backlog and condukt share exactly this)
//!
//! Intended API, to live in `harness_core::integration_lock` (one module, one
//! lock file, linked into both plugins):
//!
//! ```text
//! pub fn lock_path(any_checkout: &Path) -> PathBuf
//!     // = <git common dir of the repo>/harness-main-integration.lock
//!     // (the PRIMARY tree's `.git`, the same file from every linked worktree)
//! pub fn acquire(any_checkout: &Path, timeout: Duration)
//!     -> Result<IntegrationGuard, AcquireError>   // RAII; Err = NOT held
//! ```
//!
//! * File body: the `harness_core::run_lock::LockInfo` JSON
//!   `{"pid":<u32>,"run_id":"<diag>","acquired_at":<unix secs>}`; a lock whose
//!   pid is alive is HELD, a dead pid is reaped (same protocol as run_lock).
//! * Wait bound: env `HARNESS_INTEGRATION_LOCK_TIMEOUT_MS` (default 120000).
//!   On timeout / unreadable lock state => non-zero exit, nothing merged, and
//!   stderr contains the phrase `integration lock`.
//! * `backlog add` and `condukt worktree merge` hold it for the whole
//!   "merge into the primary tree" critical section.
//! * A MERGE_HEAD present while the lock is FREE is never touched (a crashed
//!   integrator's leftover): refuse, do not abort.
//!
//! Tests below hold the lock by writing that file with the pid of a live
//! `sleep` child, and release it by removing the file.
mod common;

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

fn tool_path(name: &str) -> PathBuf {
    for d in std::env::var("PATH").unwrap().split(':') {
        let p = PathBuf::from(d).join(name);
        if p.exists() {
            return p;
        }
    }
    panic!("no {name} on PATH");
}

struct Env {
    root: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    repo: PathBuf,
    primary: PathBuf,
    ghlog: PathBuf,
    title: String,
}

fn git_in(cwd: &Path, args: &[&str]) -> (bool, String, String) {
    let o = harness_core::git_env::scrub(&mut Command::new("git"))
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git runs");
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn git_ok(cwd: &Path, args: &[&str]) -> String {
    let (ok, out, err) = git_in(cwd, args);
    assert!(ok, "git {args:?} in {} failed: {err}", cwd.display());
    out
}

fn setup(tag: &str, pushurl_ok: bool) -> Env {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("bl-addmain-{tag}-{}-{nanos}", std::process::id()));
    let (home, bin, repo, bare, ghlog) = (
        root.join("home"),
        root.join("bin"),
        root.join("repo"),
        root.join("origin.git"),
        root.join("gh.log"),
    );
    for d in [&home, &bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    common::linked_checkout(&repo);
    let primary = root.join("repo.main");
    // The linked worktree is detached; give it a real, non-main branch.
    git_ok(&repo, &["checkout", "-q", "-b", "work/add-test"]);
    common::commit_repro(&repo);

    // bare origin, seeded with main
    std::fs::create_dir_all(&bare).unwrap();
    git_ok(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git_ok(&primary, &["push", "-q", bare.to_str().unwrap(), "main"]);
    git_ok(
        &primary,
        &["remote", "add", "origin", "https://github.com/o/r.git"],
    );
    let pushurl = if pushurl_ok {
        bare.display().to_string()
    } else {
        root.join("does-not-exist.git").display().to_string()
    };
    git_ok(&primary, &["config", "remote.origin.pushurl", &pushurl]);

    for t in ["git", "grep", "cat", "sh"] {
        symlink(tool_path(t), bin.join(t)).unwrap();
    }
    symlink("/bin/bash", bin.join("bash")).unwrap();
    let exec = |name: &str, body: &str| {
        std::fs::write(bin.join(name), body).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    exec("condukt", "#!/bin/sh\necho '{\"claimed\":false}'\nexit 1\n");
    let _ = Command::new(bin.join("condukt"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    let title = format!("addmain-{tag}-{nanos}");
    let stub = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {log}\n\
         if [ \"$1\" = issue ] && [ \"$2\" = create ]; then\n\
         \u{20} if git -C {primary} show main:.backlog/tasks.toml 2>/dev/null | grep -q '{title}'; then echo MAIN_HAS_ROW=yes >> {log}; else echo MAIN_HAS_ROW=no >> {log}; fi\n\
         \u{20} if git --git-dir {bare} show main:.backlog/tasks.toml 2>/dev/null | grep -q '{title}'; then echo ORIGIN_HAS_ROW=yes >> {log}; else echo ORIGIN_HAS_ROW=no >> {log}; fi\n\
         \u{20} echo https://github.com/o/r/issues/701\n\
         fi\nexit 0\n",
        log = ghlog.display(),
        primary = primary.display(),
        bare = bare.display(),
        title = title,
    );
    exec("gh", &stub);

    Env {
        root,
        home,
        bin,
        repo,
        primary,
        ghlog,
        title,
    }
}

fn run_add_with(e: &Env, extra: &[(&str, &str)]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_backlog"))
        .args([
            "add",
            "--title",
            &e.title,
            "--project",
            ".",
            "--repro-test",
            common::COMMITTED_REPRO,
        ])
        .current_dir(&e.repo)
        .env_clear()
        .envs(extra.iter().copied())
        .env("HOME", &e.home)
        .env("PATH", &e.bin)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn ghlog(e: &Env) -> String {
    std::fs::read_to_string(&e.ghlog).unwrap_or_default()
}

fn cleanup(e: &Env) {
    let _ = std::fs::remove_dir_all(&e.root);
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

fn hold_lock(primary: &Path) -> Holder {
    let child = Command::new("sleep").arg("300").spawn().unwrap();
    let path = primary.join(".git").join(LOCK_NAME);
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

/// A foreign, conflicting, in-progress merge in the primary tree.
fn foreign_conflicting_merge(e: &Env) {
    std::fs::write(e.primary.join("clash.txt"), "base\n").unwrap();
    git_ok(&e.primary, &["add", "clash.txt"]);
    git_ok(&e.primary, &["commit", "-q", "-m", "base clash"]);
    git_ok(&e.primary, &["branch", "other"]);
    std::fs::write(e.primary.join("clash.txt"), "main side\n").unwrap();
    git_ok(&e.primary, &["commit", "-q", "-am", "main side"]);
    git_ok(&e.primary, &["checkout", "-q", "other"]);
    std::fs::write(e.primary.join("clash.txt"), "other side\n").unwrap();
    git_ok(&e.primary, &["commit", "-q", "-am", "other side"]);
    git_ok(&e.primary, &["checkout", "-q", "main"]);
    let (ok, _, _) = git_in(&e.primary, &["merge", "--no-ff", "other"]);
    assert!(!ok, "fixture: the foreign merge must conflict");
    assert!(e.primary.join(".git/MERGE_HEAD").exists());
}

#[test]
#[ignore = "RED(orch-lock): backlog add errors on a foreign MERGE_HEAD instead of waiting for the integration lock"]
fn l2_add_waits_for_lock_holder_to_finish_its_merge_then_succeeds() {
    let e = setup("l2", true);
    foreign_conflicting_merge(&e);
    let mut holder = hold_lock(&e.primary);
    let primary = e.primary.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        // The other integrator finishes its merge, then releases the lock.
        std::fs::write(primary.join("clash.txt"), "resolved\n").unwrap();
        git_ok(&primary, &["add", "clash.txt"]);
        git_ok(&primary, &["commit", "-q", "--no-edit"]);
        holder.release();
    });
    let started = std::time::Instant::now();
    let (code, stdout, stderr) =
        run_add_with(&e, &[("HARNESS_INTEGRATION_LOCK_TIMEOUT_MS", "30000")]);
    let waited = started.elapsed();
    t.join().unwrap();
    assert!(
        waited >= std::time::Duration::from_secs(2),
        "add must have waited for the lock holder, not raced it"
    );
    assert_eq!(
        code, 0,
        "add must wait for the lock and then succeed\nstdout: {stdout}\nstderr: {stderr}"
    );
    let on_main = git_ok(&e.primary, &["show", "main:.backlog/tasks.toml"]);
    assert!(
        on_main.contains(&e.title),
        "row must be on main:\n{on_main}"
    );
    cleanup(&e);
}

#[test]
#[ignore = "RED(orch-lock): backlog add does not take the shared integration lock (L3: holding it must block add)"]
fn l3_add_blocks_while_shared_lock_is_held() {
    let e = setup("l3", true);
    let mut holder = hold_lock(&e.primary);
    let primary = e.primary.clone();
    let lock_file = holder.path.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        // Observe, at release time, whether the row had ALREADY been merged
        // to main behind the lock holder's back.
        let (_, shown, _) = git_in(&primary, &["show", "main:.backlog/tasks.toml"]);
        let _ = std::fs::remove_file(&lock_file);
        shown
    });
    let (code, stdout, stderr) =
        run_add_with(&e, &[("HARNESS_INTEGRATION_LOCK_TIMEOUT_MS", "30000")]);
    let seen_at_release = t.join().unwrap();
    holder.release();
    assert!(
        !seen_at_release.contains(&e.title),
        "add merged into main while another process held the integration lock"
    );
    assert_eq!(
        code, 0,
        "after release add must succeed\n{stdout}\n{stderr}"
    );
    cleanup(&e);
}

#[test]
#[ignore = "RED(orch-lock): no bounded integration-lock timeout; add must fail closed with a clear message"]
fn l4_add_fails_closed_when_lock_not_acquired_within_timeout() {
    let e = setup("l4a", true);
    let mut holder = hold_lock(&e.primary);
    let before = git_ok(&e.primary, &["rev-parse", "main"]);
    let (code, stdout, stderr) =
        run_add_with(&e, &[("HARNESS_INTEGRATION_LOCK_TIMEOUT_MS", "1000")]);
    holder.release();
    assert_ne!(
        code, 0,
        "must fail when the lock cannot be taken\n{stdout}\n{stderr}"
    );
    assert!(
        stderr.contains("integration lock"),
        "stderr must name the integration lock: {stderr}"
    );
    assert_eq!(
        git_ok(&e.primary, &["rev-parse", "main"]),
        before,
        "nothing may be merged to main"
    );
    assert!(
        !ghlog(&e).contains("issue create"),
        "no issue may be created when the lock was not acquired"
    );
    cleanup(&e);
}

#[test]
#[ignore = "RED(orch-lock): MERGE_HEAD with no lock holder must be refused untouched, with the integration-lock explanation"]
fn l4_add_refuses_orphan_merge_head_when_no_lock_holder() {
    let e = setup("l4b", true);
    foreign_conflicting_merge(&e);
    let merge_head = e.primary.join(".git/MERGE_HEAD");
    let before = std::fs::read_to_string(&merge_head).unwrap();
    // No holder: the lock file is absent (a crashed integrator).
    let (code, stdout, stderr) =
        run_add_with(&e, &[("HARNESS_INTEGRATION_LOCK_TIMEOUT_MS", "1000")]);
    assert_ne!(code, 0, "must refuse\n{stdout}\n{stderr}");
    assert_eq!(
        std::fs::read_to_string(&merge_head).ok().as_deref(),
        Some(before.as_str()),
        "orphan MERGE_HEAD must be left untouched"
    );
    assert!(
        stderr.contains("integration lock"),
        "refusal must say the lock is free but a merge is in progress: {stderr}"
    );
    assert!(!ghlog(&e).contains("issue create"));
    cleanup(&e);
}
