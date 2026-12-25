#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R72-1 (high): in a PINNED multi-project store a want recorded with a
//! relative project (`.`, `./`, `../B`) from repo B must keep meaning repo B.
//! `next --claim` from repo A must not match it (the relative path was resolved
//! against the CLAIM cwd instead of the recording cwd), and the stored project
//! must be the absolute canonical path, fixed at record time.
//!
//! Fixture: temp HOME, pinned store, repo A ("repo"), repo B ("other"), and a
//! sibling git dir "sib". A has one pending p2 task (verified via `list`).
//!
//! Does NOT prove: promotion of a ready want, the non-pinned store path, or
//! concurrent claims.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    other: PathBuf,
    sib: PathBuf,
    store: PathBuf,
    home: PathBuf,
}

fn git(cwd: &Path, args: &[&str]) {
    let mut c = Command::new("git");
    harness_core::git_env::scrub(&mut c);
    let out = c
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .current_dir(cwd)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("tests/red.sh"), "echo missing; exit 1\n").unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
}

fn fixture() -> Fx {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let home = base.join("home");
    let store = base.join("store");
    let repo = base.join("a").join("repo");
    let other = base.join("b").join("repo");
    let sib = base.join("b").join("sib");
    std::fs::create_dir_all(home.join(".backlog")).unwrap();
    std::fs::create_dir_all(&store).unwrap();
    for d in [&repo, &other, &sib] {
        std::fs::create_dir_all(d).unwrap();
        init_repo(d);
    }
    std::fs::write(
        home.join(".backlog").join("config.toml"),
        format!("store_dir = {:?}\n", store.to_str().unwrap()),
    )
    .unwrap();
    Fx {
        _tmp: tmp,
        repo,
        other,
        sib,
        store,
        home,
    }
}

fn run(fx: &Fx, cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut c);
    let out = c
        .args(args)
        .env("HOME", &fx.home)
        .env("FDE_TEST_GRANT_HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("CLAUDE_CODE_SESSION_ID", "r72-1")
        .env_remove("BACKLOG_DISABLE")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .expect("backlog runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Adds A's p2 task, verifies it via `list`, then records a want from `cwd`
/// with `want_project` verbatim. Returns the want id read from wants.toml.
fn setup(fx: &Fx, cwd: &Path, want_project: &str) -> String {
    let repo = fx.repo.to_str().unwrap();
    let (c, o, e) = run(
        fx,
        &fx.repo,
        &[
            "add",
            "--title",
            "leftover p2 task",
            "--project",
            repo,
            "--priority",
            "p2",
            "--repro-test",
            "bash tests/red.sh",
        ],
    );
    assert_eq!(c, 0, "setup: add p2: {o:?} {e:?}");
    let (c, o, e) = run(fx, &fx.repo, &["list", "--project", repo]);
    assert_eq!(c, 0, "setup: list: {o:?} {e:?}");
    assert!(o.contains("leftover p2 task"), "setup: p2 not listed: {o:?}");
    let (c, o, e) = run(
        fx,
        cwd,
        &[
            "want",
            "add",
            "--title",
            "the foreign want",
            "--project",
            want_project,
        ],
    );
    assert_eq!(c, 0, "setup: want add: {o:?} {e:?}");
    want_id(fx)
}

fn wants_toml(fx: &Fx) -> String {
    std::fs::read_to_string(fx.store.join("wants.toml"))
        .unwrap_or_else(|er| panic!("pinned wants.toml missing: {er}"))
}

fn want_id(fx: &Fx) -> String {
    wants_toml(fx)
        .lines()
        .find_map(|l| l.trim().strip_prefix("id = "))
        .map(|v| v.trim().trim_matches('"').to_string())
        .expect("want id in wants.toml")
}

fn assert_claims_own_p2(fx: &Fx, want_id: &str) {
    let (c, o, e) = run(fx, &fx.repo, &["next", "--claim"]);
    assert_eq!(c, 0, "claim must succeed: {o:?} {e:?}");
    assert!(
        !o.contains(want_id) && !o.contains("want_to_advance"),
        "repo A's claim must not surface repo B's want {want_id}: {o:?} {e:?}"
    );
    assert!(
        o.contains("leftover p2 task"),
        "repo A must claim its own p2 task: {o:?} {e:?}"
    );
}

#[test]
fn dot_recorded_in_other_repo_does_not_match_claiming_repo() {
    let fx = fixture();
    let id = setup(&fx, &fx.other, ".");
    assert_claims_own_p2(&fx, &id);
}

#[test]
fn dot_slash_recorded_in_other_repo_does_not_match_claiming_repo() {
    let fx = fixture();
    let id = setup(&fx, &fx.other, "./");
    assert_claims_own_p2(&fx, &id);
}

#[test]
fn relative_sibling_path_recorded_elsewhere_does_not_match_claiming_repo() {
    let fx = fixture();
    // Recorded from sib: `../repo` means repo B (b/repo); from A it would resolve to A.
    let id = setup(&fx, &fx.sib, "../repo");
    assert_claims_own_p2(&fx, &id);
}

#[test]
fn control_dot_recorded_in_same_repo_is_still_advanced() {
    let fx = fixture();
    let id = setup(&fx, &fx.repo, ".");
    let (c, o, e) = run(&fx, &fx.repo, &["next", "--claim"]);
    assert!(
        o.contains("want_to_advance") && o.contains(&id),
        "a want recorded as '.' in repo A must still come before A's p2: \
         exit={c} stdout={o:?} stderr={e:?}"
    );
    assert!(!o.contains("leftover p2 task"), "{o:?} {e:?}");
}

#[test]
fn dot_is_stored_as_absolute_canonical_repo_path() {
    let fx = fixture();
    let _id = setup(&fx, &fx.other, ".");
    let toml = wants_toml(&fx);
    let canon = fx.other.to_str().unwrap();
    let line = toml
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("project"))
        .unwrap_or_else(|| panic!("no project field in wants.toml: {toml}"));
    assert!(
        line.contains(canon),
        "stored want project must be the canonical absolute path {canon}, got {line:?}"
    );
    assert!(
        !line.contains("\".\""),
        "stored want project must not be a relative '.': {line:?}"
    );
}
