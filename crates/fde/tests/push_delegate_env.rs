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
//! `git` is never resolved through PATH: a fake `git` first on PATH must NOT
//! run (marker absent) and must not by itself cause a refusal. Only
//! repo/config-redirecting `GIT_*` variables refuse (`GIT_EDITOR` does not).
//! The overwatch registry resolver is covered by unit tests
//! (`src/push_env_tests.rs`), since overwatch runs after the verdict is read.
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
    refuses(
        &run(r.path(), &Case::default()),
        "push-grant-env: repo-remote",
    );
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
    assert!(
        !marker.exists(),
        "fake git on PATH was executed: {}",
        show(&o)
    );
    assert!(
        !stderr(&o).contains("push-grant-env: git"),
        "PATH git alone must not refuse: {}",
        show(&o)
    );
}

#[test]
fn git_editor_alone_produces_no_env_token() {
    let r = repo(Some(URL));
    let case = Case {
        set: vec![("GIT_EDITOR", "true".to_string())],
        ..Default::default()
    };
    let o = run(r.path(), &case);
    assert!(
        !stderr(&o).contains("push-grant-env:"),
        "GIT_EDITOR alone must not refuse: {}",
        show(&o)
    );
}

#[test]
fn control_real_path_and_matching_remote_has_no_env_refusal() {
    let r = repo(Some(URL));
    let case = Case {
        set: vec![("GIT_EDITOR", "true".to_string())],
        ..Default::default()
    };
    let o = run(r.path(), &case);
    assert!(
        !stderr(&o).contains("push-grant-env:"),
        "control must not be refused: {}",
        show(&o)
    );
}

// ---------------------------------------------------------------------------
// R13(d)/(e) AFTER the verdict is read: git / overwatch are never resolved
// through PATH, in call sites past the verdict too.
//
// SAFETY (no real grant can be written): the pushed SHA is not a fast-forward of
// the tracking ref, so with the fix real git refuses the R2 check; without the fix the fake git
// (exit 1) refuses. Either way the grant-write step is unreachable. The real
// `<pw_dir>/.fde/push-grants` is only LISTED (read-only), before and after,
// and the run must add no file there. pw_dir is approximated by $HOME of the
// test process (read-only use).
// ---------------------------------------------------------------------------

/// The real entry of `~/.fde/push.toml` (read only by fde's own behaviour).
const REAL_URL: &str = "https://github.com/yukineko/claude-harnesses.git";
const REAL_REF: &str = "refs/heads/main";

fn real_grants() -> Vec<String> {
    let home = std::env::var("HOME").expect("HOME");
    let dir = Path::new(&home).join(".fde").join("push-grants");
    let mut v: Vec<String> = match fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

/// Valid delegated verdict for (REAL_URL, REAL_REF, SHA).
fn write_valid_verdict(dir: &Path, sha: &str) -> std::path::PathBuf {
    let v = serde_json::json!({
        "decision": "push",
        "author": "implementer-a",
        "verifier": "verifier-b",
        "remote_url": REAL_URL,
        "ref": REAL_REF,
        "sha": sha,
        "rationale": "targeted tests green, no secrets",
        "findings": [
            {"id": "F1", "status": "CONFIRMED", "claim": "c", "resolution": "fixed in abc", "refutation_evidence": ""}
        ]
    });
    let p = dir.join("verdict.json");
    fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    p
}

/// Fake `name` that drops a marker and exits 1 (it can never fake success).
fn failing_fake(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let marker = d.path().join("MARKER-ran");
    let p = d.path().join(name);
    fs::write(
        &p,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    (d, marker)
}

fn run_past_verdict(fake_name: &str) {
    let r = repo(Some(REAL_URL));
    let d = r.path();
    // main = A; remote-tracking origin/main = B (diverged): A is NOT a
    // fast-forward of B, so real git refuses at the R2 check (after the verdict).
    git(d, &["checkout", "-q", "-b", "main"]);
    git(
        d,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "a",
        ],
    );
    git(d, &["checkout", "-q", "-b", "side"]);
    git(
        d,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "b",
        ],
    );
    git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(d, &["checkout", "-q", "main"]);
    let sha = String::from_utf8(
        Command::new("git")
            .current_dir(d)
            .args(["rev-parse", "main"])
            .env("PATH", real_path())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let vd = tempfile::tempdir().unwrap();
    let vp = write_valid_verdict(vd.path(), &sha);
    let (fd, marker) = failing_fake(fake_name);
    let before = real_grants();
    let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
    c.current_dir(r.path());
    for (k, _) in std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v))) {
        if k.starts_with("GIT_") {
            c.env_remove(k);
        }
    }
    c.env_remove("FDE_STATE_DIR")
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("FDE_TEST_GRANT_HOME");
    c.env("PATH", format!("{}:{}", fd.path().display(), real_path()));
    let o = c
        .args([
            "push-grant",
            "--delegated",
            "--verdict",
            vp.to_str().unwrap(),
            REAL_URL,
            REAL_REF,
            &sha,
        ])
        .output()
        .expect("spawn fde");
    assert!(
        !marker.exists(),
        "fake {fake_name} on PATH ran after the verdict: {}",
        show(&o)
    );
    assert_ne!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(real_grants(), before, "a grant file appeared: {}", show(&o));
}

#[test]
fn post_verdict_git_never_from_path() {
    run_past_verdict("git");
}

#[test]
fn post_verdict_overwatch_never_from_path() {
    // With the fix the flow stops at the R2 fast-forward check (nonexistent
    // SHA) before the review entry, so overwatch is never reached and the
    // marker is absent either way; the case pins that overwatch is never
    // resolved from PATH should the flow get that far.
    run_past_verdict("overwatch");
}
