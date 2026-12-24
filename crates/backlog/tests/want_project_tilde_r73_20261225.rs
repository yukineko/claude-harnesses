#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R73-1 (medium) / R73-2 (low): a want's `--project` must be fixed at
//! RECORD time. A `~/rr` recorded while it does not exist was stored literally
//! and expanded at claim time with the CLAIMER's HOME; a bare relative
//! `sub/dir` was stored verbatim and silently orphaned.
//!
//! Fixture: temp dir with two HOMEs (ha, hb) sharing one pinned store, repo
//! `hb/rr` (with a pending p2 task), a repo at `work/sub/dir`.
//!
//! Does NOT prove: promotion of a ready want, the non-pinned store path, or
//! concurrent claims.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    _tmp: tempfile::TempDir,
    ha: PathBuf,
    hb: PathBuf,
    work: PathBuf,
    store: PathBuf,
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
    let ha = base.join("ha");
    let hb = base.join("hb");
    let work = base.join("work");
    let store = base.join("store");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    for h in [&ha, &hb] {
        std::fs::create_dir_all(h.join(".backlog")).unwrap();
        std::fs::write(
            h.join(".backlog").join("config.toml"),
            format!("store_dir = {:?}\n", store.to_str().unwrap()),
        )
        .unwrap();
    }
    Fx {
        _tmp: tmp,
        ha,
        hb,
        work,
        store,
    }
}

fn run(home: &Path, cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut c);
    let out = c
        .args(args)
        .env("HOME", home)
        .env("FDE_TEST_GRANT_HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("CLAUDE_CODE_SESSION_ID", "r73")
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

fn wants_toml(fx: &Fx) -> String {
    std::fs::read_to_string(fx.store.join("wants.toml")).unwrap_or_default()
}

fn project_line(fx: &Fx) -> String {
    let toml = wants_toml(fx);
    toml.lines()
        .map(str::trim)
        .find(|l| l.starts_with("project"))
        .unwrap_or_else(|| panic!("no project field in wants.toml: {toml}"))
        .to_string()
}

/// Adds a p2 task for `repo` (from `home`), verified via `list`.
fn add_p2(home: &Path, repo: &Path) {
    let r = repo.to_str().unwrap();
    let (c, o, e) = run(
        home,
        repo,
        &[
            "add",
            "--title",
            "leftover p2 task",
            "--project",
            r,
            "--priority",
            "p2",
            "--repro-test",
            "bash tests/red.sh",
        ],
    );
    assert_eq!(c, 0, "setup: add p2: {o:?} {e:?}");
    let (c, o, e) = run(home, repo, &["list", "--project", r]);
    assert_eq!(c, 0, "setup: list: {o:?} {e:?}");
    assert!(o.contains("leftover p2 task"), "setup: p2 not listed: {o:?}");
}

fn want_add(home: &Path, cwd: &Path, project: &str) -> (i32, String, String) {
    run(
        home,
        cwd,
        &["want", "add", "--title", "the tilde want", "--project", project],
    )
}

#[test]
fn tilde_want_recorded_under_other_home_does_not_match_claimers_home() {
    let fx = fixture();
    let rr = fx.hb.join("rr");
    std::fs::create_dir_all(&rr).unwrap();
    init_repo(&rr);
    add_p2(&fx.hb, &rr);
    // Recorded under HOME=ha where ha/rr does NOT exist.
    let (c, o, e) = want_add(&fx.ha, &fx.work, "~/rr");
    assert_eq!(c, 0, "setup: want add: {o:?} {e:?}");
    // Claimed from hb/rr under HOME=hb.
    let (c, o, e) = run(&fx.hb, &rr, &["next", "--claim"]);
    assert_eq!(c, 0, "claim must succeed: {o:?} {e:?}");
    assert!(
        !o.contains("want_to_advance"),
        "a want recorded as ~/rr under HOME=ha must not advance for repo hb/rr: {o:?} {e:?}"
    );
    assert!(
        o.contains("leftover p2 task"),
        "repo hb/rr must claim its own p2 task: {o:?} {e:?}"
    );
}

#[test]
fn tilde_project_is_stored_as_absolute_path_not_literal_tilde() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx.ha, &fx.work, "~/rr");
    assert_eq!(c, 0, "want add: {o:?} {e:?}");
    let line = project_line(&fx);
    assert!(
        !line.contains('~'),
        "stored want project must be expanded at record time, got {line:?}"
    );
    assert!(
        line.contains(fx.ha.to_str().unwrap()),
        "stored want project must be the absolute path under the recording HOME {}: {line:?}",
        fx.ha.display()
    );
}

#[test]
fn bare_relative_project_is_resolved_at_record_time_or_refused() {
    let fx = fixture();
    let sub = fx.work.join("sub").join("dir");
    std::fs::create_dir_all(&sub).unwrap();
    init_repo(&sub);
    let (c, o, e) = want_add(&fx.ha, &fx.work, "sub/dir");
    if c == 2 {
        return; // refused: acceptable, nothing stored verbatim
    }
    assert_eq!(c, 0, "want add must succeed or exit 2: {o:?} {e:?}");
    let line = project_line(&fx);
    assert!(
        !line.contains("\"sub/dir\""),
        "bare relative project must not be stored verbatim: {line:?}"
    );
    assert!(
        line.contains(sub.to_str().unwrap()),
        "stored project must be canonical absolute {}: {line:?}",
        sub.display()
    );
}

#[test]
fn control_existing_tilde_repo_same_home_still_advances() {
    let fx = fixture();
    let repo = fx.ha.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    add_p2(&fx.ha, &repo);
    let (c, o, e) = want_add(&fx.ha, &fx.work, "~/repo");
    assert_eq!(c, 0, "setup: want add: {o:?} {e:?}");
    let (c, o, e) = run(&fx.ha, &repo, &["next", "--claim"]);
    assert!(
        o.contains("want_to_advance"),
        "a ~/repo want recorded and claimed under the same HOME must advance: \
         exit={c} stdout={o:?} stderr={e:?}"
    );
    assert!(!o.contains("leftover p2 task"), "{o:?} {e:?}");
}
