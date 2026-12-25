#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Want 7e94d126 (review R74K-2/R74K-3): pin the record-time rules of
//! `backlog want add --project` (`wants::resolve_record_project`) for
//! dotfiles, trailing slashes, nonexistent absolute paths, Windows-style
//! strings and dotted bare names. Temp repos live in a tempdir outside the
//! harness checkout and are `git init`ed there.
//!
//! Does NOT prove: promotion of a ready want, the non-pinned store path,
//! concurrent claims, or real Windows path semantics.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    _tmp: tempfile::TempDir,
    home: PathBuf,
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
    let home = base.join("home");
    let work = base.join("work");
    let store = base.join("store");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(home.join(".backlog")).unwrap();
    std::fs::write(
        home.join(".backlog").join("config.toml"),
        format!("store_dir = {:?}\n", store.to_str().unwrap()),
    )
    .unwrap();
    Fx {
        _tmp: tmp,
        home,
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
        .env("CLAUDE_CODE_SESSION_ID", "r74k")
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
}

fn want_add(home: &Path, cwd: &Path, project: &str) -> (i32, String, String) {
    run(
        home,
        cwd,
        &["want", "add", "--title", "the edge want", "--project", project],
    )
}

/// Claims from `repo`; true when the want advanced.
fn advances(fx: &Fx, repo: &Path) -> bool {
    let (_c, o, _e) = run(&fx.home, repo, &["next", "--claim"]);
    o.contains("want_to_advance")
}

#[test]
fn dotfile_dir_that_is_a_repo_is_stored_canonical_absolute() {
    let fx = fixture();
    let hidden = fx.work.join(".hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    init_repo(&hidden);
    let (c, o, e) = want_add(&fx.home, &fx.work, ".hidden");
    assert_eq!(c, 0, "want add .hidden: {o:?} {e:?}");
    let line = project_line(&fx);
    let canon = std::fs::canonicalize(&hidden).unwrap();
    assert!(
        line.contains(canon.to_str().unwrap()),
        "must store canonical absolute {}: {line:?}",
        canon.display()
    );
    assert!(
        !line.contains("\".hidden\""),
        "relative `.hidden` stored verbatim: {line:?}"
    );
}

#[test]
fn dotfile_dir_absent_is_refused_and_nothing_written() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx.home, &fx.work, ".hidden");
    assert_eq!(c, 2, "absent .hidden must exit 2: {o:?} {e:?}");
    assert!(
        wants_toml(&fx).trim().is_empty() || !wants_toml(&fx).contains("[[want"),
        "nothing may be written: {:?}",
        wants_toml(&fx)
    );
    assert!(!wants_toml(&fx).contains("the edge want"));
}

#[test]
fn trailing_slash_existing_repo_stored_canonical_without_slash() {
    let fx = fixture();
    let sub = fx.work.join("sub").join("dir");
    std::fs::create_dir_all(&sub).unwrap();
    init_repo(&sub);
    let (c, o, e) = want_add(&fx.home, &fx.work, "sub/dir/");
    assert_eq!(c, 0, "want add sub/dir/: {o:?} {e:?}");
    let line = project_line(&fx);
    let canon = std::fs::canonicalize(&sub).unwrap();
    let want = format!("\"{}\"", canon.to_str().unwrap());
    assert!(
        line.ends_with(&want),
        "must store canonical absolute path with no trailing slash {want}: {line:?}"
    );
}

#[test]
fn nonexistent_absolute_is_stored_absolute_and_never_matches_claimer() {
    let fx = fixture();
    let repo = fx.work.join("claimer");
    std::fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    add_p2(&fx.home, &repo);
    let nope = fx.work.join("x").join("nope");
    let given = format!("{}/", nope.display());
    let (c, o, e) = want_add(&fx.home, &fx.work, &given);
    assert_eq!(c, 0, "nonexistent absolute is accepted: {o:?} {e:?}");
    let line = project_line(&fx);
    assert!(
        line.contains(nope.to_str().unwrap()),
        "stored value must be the absolute path given: {line:?}"
    );
    assert!(!line.contains("~"), "no literal tilde: {line:?}");
    assert!(
        !advances(&fx, &repo),
        "a want for a nonexistent absolute path must not match another repo"
    );
}

#[test]
fn windows_style_name_is_stored_verbatim_and_does_not_false_match() {
    let fx = fixture();
    let repo = fx.work.join("claimer");
    std::fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    add_p2(&fx.home, &repo);
    let (c, o, e) = want_add(&fx.home, &fx.work, r"C:\x\y");
    assert_eq!(c, 0, "want add C:\\x\\y: {o:?} {e:?}");
    let line = project_line(&fx);
    // TOML basic string escapes backslashes; accept either encoding.
    assert!(
        line.contains(r"C:\\x\\y") || line.contains(r"C:\x\y"),
        "must be stored verbatim as a bare name: {line:?}"
    );
    assert!(
        !line.contains(fx.work.to_str().unwrap()),
        "must not be cwd-joined: {line:?}"
    );
    let (c, o, e) = run(&fx.home, &repo, &["next", "--claim"]);
    assert!(
        !o.contains("want_to_advance"),
        "Windows-style bare name must not match an unrelated repo: {o:?} {e:?}"
    );
    assert_eq!(c, 0, "claim: {o:?} {e:?}");
    assert!(o.contains("leftover p2 task"), "p2 must be claimed: {o:?}");
}

#[test]
fn dotted_bare_name_stored_verbatim_and_matches_only_by_name() {
    let fx = fixture();
    let mine = fx.work.join("my.repo");
    let other = fx.work.join("other");
    let near = fx.work.join("xmy.repo");
    for r in [&mine, &other, &near] {
        std::fs::create_dir_all(r).unwrap();
        init_repo(r);
    }
    let (c, o, e) = want_add(&fx.home, &fx.work, "my.repo");
    assert_eq!(c, 0, "want add my.repo: {o:?} {e:?}");
    let line = project_line(&fx);
    assert!(
        line.ends_with("\"my.repo\""),
        "bare name stored verbatim: {line:?}"
    );
    assert!(!advances(&fx, &other), "must not match unrelated repo");
    assert!(!advances(&fx, &near), "must not match suffix-sharing repo");
    assert!(advances(&fx, &mine), "must match the repo named my.repo");
}
