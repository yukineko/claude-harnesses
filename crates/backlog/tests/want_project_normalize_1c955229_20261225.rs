#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 1c955229 (p1): `backlog next --claim` promotes wants between p1 and
//! p2 (order p0 -> p1 -> want -> p2). In a PINNED multi-project store
//! (`store_dir` in ~/.backlog/config.toml) the want's `project` is compared with
//! the claim's project WITHOUT normalisation, so a want recorded through a
//! symlink to the repo, a linked worktree path of the repo, or `.` is not
//! matched and a p2 task is claimed ahead of it.
//!
//! Fixture: temp HOME (pinned store dir under the temp dir), a temp git repo
//! with a committed `tests/red.sh`, a symlink to it, and a linked worktree of
//! it. One pending p2 task (project = canonical repo path) and one captured
//! want per case; `next --claim` is run from the repo root. A captured want is
//! not promoted but advanced: stdout is `{"want_to_advance":{"id":..}}` and
//! nothing is claimed. A claimed p2 prints the task JSON instead.
//!
//! Does NOT prove: a ready want (promotion into a task) is matched, the
//! non-pinned (per-repo store) path, or concurrent claims.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    link: PathBuf,
    wt: PathBuf,
    other: PathBuf,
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
    let repo = base.join("repo");
    let other = base.join("other");
    let link = base.join("link");
    let wt = base.join("wt");
    std::fs::create_dir_all(home.join(".backlog")).unwrap();
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    init_repo(&repo);
    init_repo(&other);
    std::os::unix::fs::symlink(&repo, &link).unwrap();
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "feature", wt.to_str().unwrap()],
    );
    std::fs::write(
        home.join(".backlog").join("config.toml"),
        format!("store_dir = {:?}\n", store.to_str().unwrap()),
    )
    .unwrap();
    Fx {
        _tmp: tmp,
        repo,
        link,
        wt,
        other,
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
        .env("CLAUDE_CODE_SESSION_ID", "norm-1c95")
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

/// Pinned store with one p2 task (canonical repo project) and one captured
/// want recorded under `want_project` (passed verbatim to `want add`).
/// Returns the want id.
fn setup(fx: &Fx, want_project: &str) -> String {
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
    let (c, o, e) = run(
        fx,
        &fx.repo,
        &[
            "want",
            "add",
            "--title",
            "the captured want",
            "--project",
            want_project,
        ],
    );
    assert_eq!(c, 0, "setup: want add: {o:?} {e:?}");
    let (c, o, e) = run(fx, &fx.repo, &["want", "list", "--project", repo]);
    assert_eq!(c, 0, "setup: want list: {o:?} {e:?}");
    // The want must be on disk in the pinned store (not silently dropped).
    let wants = std::fs::read_to_string(fx._tmp.path().join("store").join("wants.toml"))
        .or_else(|_| {
            std::fs::read_to_string(
                std::fs::canonicalize(fx._tmp.path())
                    .unwrap()
                    .join("store")
                    .join("wants.toml"),
            )
        })
        .unwrap_or_else(|er| panic!("setup: pinned wants.toml missing: {er}; list={o:?}"));
    assert!(wants.contains("the captured want"), "setup: {wants}");
    let id = wants
        .lines()
        .find_map(|l| l.trim().strip_prefix("id = "))
        .map(|v| v.trim().trim_matches('"').to_string())
        .expect("want id in wants.toml");
    id
}

fn claim(fx: &Fx) -> (i32, String, String) {
    run(fx, &fx.repo, &["next", "--claim"])
}

fn assert_want_first(fx: &Fx, want_id: &str) {
    let (c, o, e) = claim(fx);
    assert!(
        o.contains("want_to_advance") && o.contains(want_id),
        "the captured want {want_id} must come before the p2 task; \
         exit={c} stdout={o:?} stderr={e:?}"
    );
    assert!(
        !o.contains("leftover p2 task"),
        "the p2 task must not be claimed ahead of the want: {o:?} {e:?}"
    );
}

#[test]
fn control_want_recorded_as_canonical_repo_path_is_matched() {
    let fx = fixture();
    let id = setup(&fx, fx.repo.to_str().unwrap());
    assert_want_first(&fx, &id);
}

#[test]
fn want_recorded_via_symlink_is_matched() {
    let fx = fixture();
    let id = setup(&fx, fx.link.to_str().unwrap());
    assert_want_first(&fx, &id);
}

#[test]
fn want_recorded_as_linked_worktree_path_is_matched() {
    let fx = fixture();
    let id = setup(&fx, fx.wt.to_str().unwrap());
    assert_want_first(&fx, &id);
}

#[test]
fn want_recorded_as_dot_from_repo_root_is_matched() {
    let fx = fixture();
    let id = setup(&fx, ".");
    assert_want_first(&fx, &id);
}

#[test]
fn control_want_for_a_different_repo_is_not_promoted() {
    let fx = fixture();
    let _id = setup(&fx, fx.other.to_str().unwrap());
    let (c, o, e) = claim(&fx);
    assert_eq!(c, 0, "claim must succeed: {o:?} {e:?}");
    assert!(
        o.contains("leftover p2 task") && !o.contains("want_to_advance"),
        "a want for another repo must not preempt this repo's p2: {o:?} {e:?}"
    );
}
