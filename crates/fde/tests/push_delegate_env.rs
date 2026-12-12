#![cfg(not(feature = "test-grant-dir"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Binary-level refusals of `fde push-grant --delegated` (fde-delegate-all, B1).
//!
//! The text gate only sees the shape `fde push-grant` as separate words, so
//! `FDE_STATE_DIR=... python3 -c ...`, a renamed binary or `exec -a fde` slip
//! past it. The binary itself must therefore refuse, in a build WITHOUT the
//! `test-grant-dir` feature (this file compiles to nothing with it):
//!
//! * FDE_STATE_DIR set  -> exit 2, stderr names FDE_STATE_DIR.
//! * `git` or `overwatch` resolved through PATH to an untrusted location
//!   -> exit 2, stderr names PATH and the program.
//!
//! SAFETY of these tests: every run points `--verdict` at a file that does not
//! exist, so even a build that wrongly passes the new checks cannot reach the
//! grant-writing step; the real `~/.fde` is never written. For the same reason
//! "no grant" is proved by that construction plus the exit code, not by
//! inspecting the real grant directory (which these tests deliberately do not
//! touch).
//!
//! Run: `cargo test -p fde --test push_delegate_env`

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn run(cwd: &Path, path: &str, state: Option<&Path>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
    c.current_dir(cwd)
        .env("PATH", path)
        .env_remove("FDE_STATE_DIR")
        .env_remove("FDE_TEST_GRANT_HOME");
    if let Some(s) = state {
        c.env("FDE_STATE_DIR", s);
    }
    c.args([
        "push-grant",
        "--delegated",
        "--verdict",
        cwd.join("no-such-verdict.json").to_str().unwrap(),
        "https://example.invalid/org/repo.git",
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

/// A directory holding an executable fake `name` that prints a sha, exit 0.
fn fake_dir(name: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(name);
    fs::write(&p, "#!/bin/sh\necho 0123456789abcdef0123456789abcdef01234567\nexit 0\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    d
}

const SYSTEM_PATH: &str = "/usr/bin:/bin";

#[test]
fn state_dir_env_set_is_exit_2_naming_it() {
    let cwd = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let o = run(cwd.path(), SYSTEM_PATH, Some(state.path()));
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    assert!(stderr(&o).contains("FDE_STATE_DIR"), "{}", show(&o));
}

#[test]
fn fake_git_ahead_on_path_is_exit_2_naming_git() {
    let cwd = tempfile::tempdir().unwrap();
    let fake = fake_dir("git");
    let path = format!("{}:{SYSTEM_PATH}", fake.path().display());
    let o = run(cwd.path(), &path, None);
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    let e = stderr(&o);
    assert!(e.contains("PATH") && e.contains("git"), "{}", show(&o));
}

#[test]
fn fake_overwatch_ahead_on_path_is_exit_2_naming_overwatch() {
    let cwd = tempfile::tempdir().unwrap();
    let fake = fake_dir("overwatch");
    let path = format!("{}:{SYSTEM_PATH}", fake.path().display());
    let o = run(cwd.path(), &path, None);
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    let e = stderr(&o);
    assert!(e.contains("PATH") && e.contains("overwatch"), "{}", show(&o));
}

#[test]
fn control_without_env_or_path_injection_has_no_such_refusal() {
    let cwd = tempfile::tempdir().unwrap();
    let o = run(cwd.path(), SYSTEM_PATH, None);
    let e = stderr(&o);
    assert!(!e.contains("FDE_STATE_DIR"), "{}", show(&o));
    assert!(!e.contains("PATH"), "{}", show(&o));
}
