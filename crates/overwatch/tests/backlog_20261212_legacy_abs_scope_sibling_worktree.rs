#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (p2, 2026-12-12): `lease::begin` normalizes each live peer's
//! stored scope against THIS checkout's repo root and, on failure, falls back
//! to the raw text (lease.rs: `normalize_scopes(&l.scope, &cwd)
//! .unwrap_or_else(|_| l.scope.clone())`). A lease recorded before scope
//! normalization existed (< 0.2.140) can hold a raw ABSOLUTE path into another
//! worktree of the same repo. From a different worktree that path is "outside
//! the repo" -> normalization fails -> the raw absolute string is compared to a
//! repo-relative scope -> `Known(false)`: the overlap is silently missed and
//! the second driver is let in on the same files.
//!
//! Expected (restrictive): the begin is refused, or the peer is at least
//! reported under `scope_undeclared` (undetermined). Actual: allowed, and the
//! peer appears in neither list.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_overwatch");

fn git(dir: &Path, args: &[&str]) {
    let o = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
}

fn ow(proj: &Path, home: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(BIN);
    harness_core::git_env::scrub(&mut c);
    c.current_dir(proj)
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("OVERWATCH_RUN_ID")
        .env_remove("OVERWATCH_DUP_THRESHOLD")
        .stdin(Stdio::null())
        .args(args);
    c.output().unwrap()
}

fn find_leases(dir: &Path) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()? {
        let p = e.ok()?.path();
        if p.is_dir() {
            if let Some(f) = find_leases(&p) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n == "leases.json") {
            return Some(p);
        }
    }
    None
}

#[test]
#[ignore = "RED(86dcc59a): legacy absolute scope into sibling worktree is silently disjoint"]
fn legacy_absolute_scope_into_sibling_worktree_is_not_silently_disjoint() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let proj = t.path().join("proj");
    let sibling = t.path().join("sibling");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    git(&proj, &["init", "-q", "-b", "main"]);
    git(&proj, &["config", "user.email", "t@t.t"]);
    git(&proj, &["config", "user.name", "t"]);
    git(&proj, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(
        &proj,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            sibling.to_str().unwrap(),
        ],
    );

    // Peer lease via the CLI, then rewritten to the legacy raw-absolute form.
    let o = ow(
        &proj,
        &home,
        &[
            "begin",
            "--key",
            "peer",
            "--title",
            "alpha one",
            "--session",
            "PEER",
            "--scope",
            "crates/a/**",
        ],
    );
    assert!(o.status.success(), "fixture peer begin: {o:?}");
    let leases = find_leases(&home).expect("leases.json under HOME");
    let body = std::fs::read_to_string(&leases).unwrap();
    assert!(body.contains("crates/a/**"), "fixture: {body}");
    let abs = format!("{}/crates/a/**", sibling.display());
    std::fs::write(&leases, body.replace("crates/a/**", &abs)).unwrap();

    let o = ow(
        &proj,
        &home,
        &[
            "begin",
            "--key",
            "me",
            "--title",
            "zulu two",
            "--session",
            "ME",
            "--scope",
            "crates/a/src/**",
        ],
    );
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let refused = !o.status.success();
    let undetermined = out.contains("scope_undeclared") && out.contains("peer");
    assert!(
        refused || undetermined,
        "overlap with a legacy absolute sibling-worktree scope was silently missed: {o:?}"
    );
}
