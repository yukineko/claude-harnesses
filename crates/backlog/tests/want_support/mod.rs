#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Shared fixture for the `want_*.rs` RED tests (docs/specs/wants-list.md §6, §8).
//! Builds a throw-away git repo (primary checkout on `main`, a committed
//! `.backlog/tasks.toml`) plus one linked worktree, and an isolated HOME, so
//! nothing here can touch the real repo's `.backlog` or `~/.backlog`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct Fx {
    pub _tmp: tempfile::TempDir,
    pub primary: PathBuf,
    pub linked: PathBuf,
    pub home: PathBuf,
}

pub const SEED_TASKS: &str = "# seeded issue store\n";

pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn fixture() -> Fx {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let primary = base.join("primary");
    let home = base.join("home");
    std::fs::create_dir_all(&primary).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    git(&primary, &["init", "-q", "-b", "main"]);
    std::fs::write(primary.join("README"), "x\n").unwrap();
    std::fs::create_dir_all(primary.join(".backlog")).unwrap();
    std::fs::write(primary.join(".backlog/tasks.toml"), SEED_TASKS).unwrap();
    git(&primary, &["add", "-A"]);
    git(&primary, &["commit", "-q", "-m", "init"]);
    let linked = base.join("linked");
    git(
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            linked.to_str().unwrap(),
        ],
    );
    Fx {
        _tmp: tmp,
        primary,
        linked,
        home,
    }
}

fn command(fx: &Fx, cwd: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut c);
    c.args(args)
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("BACKLOG_DISABLE")
        .current_dir(cwd)
        .stdin(Stdio::null());
    c
}

pub fn run(fx: &Fx, cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let out = command(fx, cwd, args).output().expect("backlog runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

pub fn spawn(fx: &Fx, cwd: &Path, args: &[&str]) -> Child {
    command(fx, cwd, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("backlog spawns")
}

pub fn wants_path(root: &Path) -> PathBuf {
    root.join(".backlog").join("wants.toml")
}

pub fn tasks_path(root: &Path) -> PathBuf {
    root.join(".backlog").join("tasks.toml")
}

pub fn want_add(fx: &Fx, cwd: &Path, title: &str) -> (i32, String, String) {
    run(
        fx,
        cwd,
        &[
            "want",
            "add",
            "--title",
            title,
            "--project",
            cwd.to_str().unwrap(),
        ],
    )
}

pub fn want_list(fx: &Fx, cwd: &Path) -> (i32, String, String) {
    run(
        fx,
        cwd,
        &["want", "list", "--project", cwd.to_str().unwrap()],
    )
}

pub fn want_next(fx: &Fx, cwd: &Path) -> (i32, String, String) {
    run(
        fx,
        cwd,
        &["want", "next", "--project", cwd.to_str().unwrap()],
    )
}

/// Run `backlog want <args...>` from `cwd` (store resolved from cwd; the
/// spec's §4 table gives ID-taking subcommands no `--project`).
pub fn want(fx: &Fx, cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let mut a = vec!["want"];
    a.extend_from_slice(args);
    run(fx, cwd, &a)
}

pub fn commit_all(fx: &Fx, msg: &str) {
    git(&fx.linked, &["add", "-A"]);
    git(&fx.linked, &["commit", "-q", "-m", msg]);
}

/// Commit a RED (exit 1) and a GREEN (exit 0) script, tracked under `tests/`
/// in the linked worktree (the runner allowlist admits `bash <tracked script>`).
pub fn commit_scripts(fx: &Fx) {
    let d = fx.linked.join("tests");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("red.sh"), "echo behaviour missing; exit 1\n").unwrap();
    std::fs::write(d.join("green.sh"), "echo fine; exit 0\n").unwrap();
    commit_all(fx, "scripts");
}

/// Id of the want whose `want list` line contains `title` (first TAB column).
pub fn want_id(fx: &Fx, title: &str) -> String {
    let (code, out, err) = want_list(fx, &fx.linked);
    assert_eq!(code, 0, "want list: out={out:?} err={err:?}");
    out.lines()
        .find(|l| l.contains(title))
        .and_then(|l| l.split('\t').next())
        .unwrap_or_else(|| panic!("no want titled {title:?} in {out:?}"))
        .to_string()
}

/// Status column (second TAB field) of want `id` in `want list`.
pub fn want_status(fx: &Fx, id: &str) -> String {
    let (_, out, _) = want_list(fx, &fx.linked);
    out.lines()
        .find(|l| l.starts_with(id))
        .and_then(|l| l.split('\t').nth(1))
        .unwrap_or_else(|| panic!("want {id} not in {out:?}"))
        .to_string()
}

/// Add a want (committed) and return its id. Scripts are committed first.
pub fn captured_want(fx: &Fx, title: &str) -> String {
    commit_scripts(fx);
    let (c, o, e) = want_add(fx, &fx.linked, title);
    assert_eq!(c, 0, "control add: {o:?} {e:?}");
    commit_all(fx, "wants");
    want_id(fx, title)
}

/// Drive a want to `ready` with the committed RED script.
pub fn ready_want(fx: &Fx, title: &str) -> String {
    let id = captured_want(fx, title);
    let (c, o, e) = want(
        fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "ready must succeed on a failing script: {o:?} {e:?}");
    commit_all(fx, "ready");
    id
}
