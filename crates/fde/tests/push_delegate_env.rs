#![cfg(not(feature = "test-grant-dir"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Binary-level refusals of `fde push-grant --delegated` (fde-delegate-all, R13).
//!
//! The text gate cannot see every spawn shape, so the binary itself must refuse
//! in a build WITHOUT the `test-grant-dir` feature (this file compiles to
//! nothing with it). Exit 2 plus a distinct stderr token per cause:
//!
//! * FDE_STATE_DIR / empty FDE_STATE_DIR with HOME / HARNESS_SANDBOX_HOME
//!   -> `push-grant-env: state-dir`
//! * any `GIT_*` variable -> `push-grant-env: GIT_`
//! * cwd repo without a remote equal to the URL argument -> `push-grant-env: repo-remote`
//!
//! `git` and `overwatch` are never resolved through PATH or the cache prefix:
//! a fake of either must NOT run (marker absent), and a fake `git` first on
//! PATH must not by itself cause a refusal.
//!
//! SAFETY: every run passes a nonexistent `--verdict`, so even a wrong build
//! cannot reach the grant-writing step; the real `~/.fde` is never written.
//!
//! Run: `cargo test -p fde --test push_delegate_env`

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const URL: &str = "https://example.invalid/org/repo.git";

/// Env tweaks applied on top of a scrubbed environment.
#[derive(Default)]
struct Case<'a> {
    set: Vec<(&'a str, String)>,
    path: Option<String>,
}

fn real_path() -> String {
    std::env::var_os("PATH")
        .expect("PATH")
        .to_string_lossy()
        .to_string()
}

fn run(cwd: &Path, case: &Case) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
    c.current_dir(cwd);
    for (k, _) in std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v))) {
        if k.starts_with("GIT_") {
            c.env_remove(k);
        }
    }
    c.env_remove("FDE_STATE_DIR")
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("FDE_TEST_GRANT_HOME");
    c.env("PATH", case.path.clone().unwrap_or_else(real_path));
    for (k, v) in &case.set {
        c.env(k, v);
    }
    c.args([
        "push-grant",
        "--delegated",
        "--verdict",
        cwd.join("no-such-verdict.json").to_str().unwrap(),
        URL,
        "refs/heads/main",
        SHA,
    ])
    .output()
    .expect("spawn fde")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

fn show(o: &Output) -> String {
    format!("status={:?} stderr={}", o.status.code(), stderr(o))
}

/// Run git with a scrubbed environment and the real PATH.
fn git(dir: &Path, args: &[&str]) {
    let mut c = Command::new("git");
    c.current_dir(dir).args(args).env("PATH", real_path());
    for (k, _) in std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v))) {
        if k.starts_with("GIT_") {
            c.env_remove(k);
        }
    }
    let o = c.output().expect("git");
    assert!(o.status.success(), "git {args:?}: {}", show(&o));
}

/// A temp repo; `remote` becomes `origin` when given.
fn repo(remote: Option<&str>) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    if let Some(u) = remote {
        git(d.path(), &["remote", "add", "origin", u]);
    }
    d
}

/// A directory holding an executable fake `name` that drops a marker, exit 0.
fn fake_dir(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let marker = d.path().join("MARKER-ran");
    let p = d.path().join(name);
    fs::write(
        &p,
        format!("#!/bin/sh\ntouch '{}'\necho {SHA}\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    (d, marker)
}

fn refuses(o: &Output, token: &str) {
    assert_eq!(o.status.code(), Some(2), "{}", show(o));
    assert!(stderr(o).contains(token), "want {token}: {}", show(o));
}

#[test]
fn fde_state_dir_set_refuses_state_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(Some(URL));
    let case = Case {
        set: vec![("FDE_STATE_DIR", tmp.path().display().to_string())],
        ..Default::default()
    };
    refuses(&run(r.path(), &case), "push-grant-env: state-dir");
}

#[test]
fn empty_fde_state_dir_with_tmp_home_refuses_state_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(Some(URL));
    let case = Case {
        set: vec![
            ("FDE_STATE_DIR", String::new()),
            ("HOME", tmp.path().display().to_string()),
        ],
        ..Default::default()
    };
    refuses(&run(r.path(), &case), "push-grant-env: state-dir");
}

#[test]
fn sandbox_home_refuses_state_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(Some(URL));
    let case = Case {
        set: vec![("HARNESS_SANDBOX_HOME", tmp.path().display().to_string())],
        ..Default::default()
    };
    refuses(&run(r.path(), &case), "push-grant-env: state-dir");
}

#[test]
fn git_dir_set_refuses_git_env() {
    let other = repo(Some(URL));
    let r = repo(Some(URL));
    let case = Case {
        set: vec![("GIT_DIR", other.path().join(".git").display().to_string())],
        ..Default::default()
    };
    refuses(&run(r.path(), &case), "push-grant-env: GIT_");
}

#[test]
fn repo_without_matching_remote_refuses_repo_remote() {
    let r = repo(Some("https://example.invalid/other/thing.git"));
    refuses(&run(r.path(), &Case::default()), "push-grant-env: repo-remote");
}

#[test]
fn fake_git_first_on_path_is_not_executed_and_does_not_refuse() {
    let (fake, marker) = fake_dir("git");
    let r = repo(Some(URL));
    let case = Case {
        path: Some(format!("{}:{}", fake.path().display(), real_path())),
        ..Default::default()
    };
    let o = run(r.path(), &case);
    assert!(!marker.exists(), "fake git on PATH was executed: {}", show(&o));
    assert!(
        !stderr(&o).contains("push-grant-env: git"),
        "PATH git alone must not refuse: {}",
        show(&o)
    );
}

#[test]
fn fake_overwatch_first_on_path_is_not_executed() {
    let (fake, marker) = fake_dir("overwatch");
    let r = repo(Some(URL));
    let case = Case {
        path: Some(format!("{}:{}", fake.path().display(), real_path())),
        ..Default::default()
    };
    let o = run(r.path(), &case);
    assert!(!marker.exists(), "fake overwatch on PATH ran: {}", show(&o));
}

#[test]
fn fake_overwatch_under_temp_dir_is_not_executed() {
    let (fake, marker) = fake_dir("overwatch");
    let r = repo(Some(URL));
    // Last on PATH and also mirrored under a cache-shaped prefix inside the temp dir.
    let cache = fake.path().join(".claude/plugins/cache/overwatch/bin");
    fs::create_dir_all(&cache).unwrap();
    fs::copy(fake.path().join("overwatch"), cache.join("overwatch")).unwrap();
    let case = Case {
        path: Some(format!("{}:{}", real_path(), fake.path().display())),
        ..Default::default()
    };
    let o = run(r.path(), &case);
    assert!(!marker.exists(), "fake overwatch under temp ran: {}", show(&o));
}

#[test]
fn control_real_path_and_matching_remote_has_no_env_refusal() {
    let r = repo(Some(URL));
    let o = run(r.path(), &Case::default());
    assert!(
        !stderr(&o).contains("push-grant-env:"),
        "control must not be refused: {}",
        show(&o)
    );
}
