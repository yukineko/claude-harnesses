//! spec harness-wave1 R1: `harness_core::scope` — (user, repo) の決定論的解決。
//!
//! RED 先行: `scope` モジュールが未実装の間はコンパイルエラーで落ちる。
//! 偽 GREEN 対策として、Undetermined を期待するテストは同じ fixture で Known になる正例を併せて確認する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use harness_core::scope::{resolve, resolve_with, scoped_dir, RepoKey, Scope, UserId};
use harness_core::verdict::Determination;

fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new("git");
    harness_core::git_env::scrub(&mut cmd);
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .output()
        .expect("git must be runnable for this test")
}

fn ok(out: std::process::Output) {
    assert!(out.status.success(), "git failed: {out:?}");
}

/// main repo（初期 commit 済み）と linked worktree を持つ fixture。
struct Fixture {
    tmp: tempfile::TempDir,
    main: PathBuf,
    linked: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let main = base.join("repo");
    let linked = base.join("wt");
    std::fs::create_dir_all(&main).unwrap();
    ok(git(&main, &["init", "-q"]));
    std::fs::write(main.join("a.txt"), "x").unwrap();
    ok(git(&main, &["add", "a.txt"]));
    ok(git(&main, &["commit", "-q", "-m", "seed"]));
    ok(git(
        &main,
        &["worktree", "add", "-q", "-b", "w", linked.to_str().unwrap()],
    ));
    Fixture { tmp, main, linked }
}

fn second_repo(f: &Fixture) -> PathBuf {
    let other = f.tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    ok(git(&other, &["init", "-q"]));
    other
}

fn uid(s: &str) -> impl FnOnce() -> Determination<UserId> {
    let s = s.to_string();
    move || Determination::Known(UserId::new(&s))
}

fn known(d: Determination<Scope>, what: &str) -> Scope {
    match d {
        Determination::Known(s) => s,
        Determination::Undetermined(u) => {
            panic!("{what}: expected Known, got Undetermined: {}", u.as_str())
        }
    }
}

fn assert_undetermined(d: Determination<Scope>, what: &str) {
    if let Determination::Known(s) = d {
        panic!(
            "{what}: expected Undetermined, got Known(user={:?}, repo={:?})",
            s.user(),
            s.repo()
        );
    }
}

// ---- acceptance 1: main / linked worktree は同じ RepoKey ----

#[test]
fn main_and_linked_worktree_resolve_to_same_repo_key() {
    let f = fixture();
    let a = known(resolve_with(uid("1000"), &f.main), "main worktree");
    let b = known(resolve_with(uid("1000"), &f.linked), "linked worktree");
    assert_eq!(
        a.repo(),
        b.repo(),
        "linked worktree must map to main's RepoKey"
    );
    assert_eq!(a, b, "same user + same repo => equal Scope");
}

#[test]
fn repo_key_from_subdirectory_equals_root_key() {
    let f = fixture();
    let sub = f.linked.join("deep").join("er");
    std::fs::create_dir_all(&sub).unwrap();
    let root = known(resolve_with(uid("1000"), &f.main), "root");
    let from_sub = known(resolve_with(uid("1000"), &sub), "linked subdir");
    assert_eq!(root.repo(), from_sub.repo());
}

#[test]
fn different_repos_get_different_repo_keys() {
    // 対照: 常に同じ定数キーを返す実装を弾く。
    let f = fixture();
    let other = second_repo(&f);
    let a = known(resolve_with(uid("1000"), &f.main), "repo");
    let b = known(resolve_with(uid("1000"), &other), "other repo");
    assert_ne!(a.repo(), b.repo());
    assert!(!a.repo().as_str().is_empty(), "RepoKey must not be empty");
}

// ---- acceptance 2: git の外は Undetermined ----

#[test]
fn outside_git_work_tree_is_undetermined_but_inside_is_known() {
    let f = fixture();
    let outside = tempfile::tempdir().unwrap();
    // 前提: git 自身に「外」と言わせる（resolve の自己申告に依存しない）。
    let probe = git(outside.path(), &["rev-parse", "--is-inside-work-tree"]);
    assert!(
        !probe.status.success(),
        "precondition: tempdir must be outside any git work tree: {probe:?}"
    );
    assert_undetermined(resolve_with(uid("1000"), outside.path()), "outside git");
    // 対照: 同じ user_source で repo 内なら Known。
    let _ = known(resolve_with(uid("1000"), &f.main), "inside git");
}

#[test]
fn nonexistent_cwd_is_undetermined() {
    let f = fixture();
    let gone = f.tmp.path().join("no-such-dir");
    assert_undetermined(resolve_with(uid("1000"), &gone), "nonexistent cwd");
}

// ---- acceptance 3: user_source 失敗 -> Undetermined ----

#[test]
fn failing_user_source_makes_scope_undetermined_even_in_a_repo() {
    let f = fixture();
    // 対照: 同じ cwd で user が取れれば Known。
    let _ = known(resolve_with(uid("1000"), &f.main), "control");
    assert_undetermined(
        resolve_with(|| Determination::undetermined("no uid"), &f.main),
        "user_source failure",
    );
}

#[test]
fn failing_user_source_is_undetermined_for_linked_worktree_too() {
    let f = fixture();
    assert_undetermined(
        resolve_with(|| Determination::undetermined("no uid"), &f.linked),
        "user_source failure (linked)",
    );
}

// ---- acceptance 4: 別 UserId -> user が異なる ----

#[test]
fn different_user_ids_give_different_users_same_repo() {
    let f = fixture();
    let a = known(resolve_with(uid("1000"), &f.main), "uid 1000");
    let b = known(resolve_with(uid("2000"), &f.main), "uid 2000");
    assert_ne!(a.user(), b.user());
    assert_eq!(a.user().as_str(), "1000");
    assert_eq!(b.user().as_str(), "2000");
    assert_eq!(a.repo(), b.repo(), "repo は user に依存しない");
    assert_ne!(a, b);
}

// ---- acceptance 5: scoped_dir ----

#[test]
fn scoped_dir_is_base_user_repo_key() {
    let f = fixture();
    let s = known(resolve_with(uid("1000"), &f.main), "scope");
    let base = Path::new("/var/lib/harness-test-base");
    let want = base.join(s.user().as_str()).join(s.repo().as_str());
    assert_eq!(scoped_dir(base, &s), want);
}

#[test]
fn scoped_dir_differs_when_only_user_differs() {
    let f = fixture();
    let a = known(resolve_with(uid("1000"), &f.main), "a");
    let b = known(resolve_with(uid("2000"), &f.main), "b");
    assert_eq!(a.repo(), b.repo(), "前提: repo は同じ");
    let base = Path::new("/base");
    assert_ne!(scoped_dir(base, &a), scoped_dir(base, &b));
}

#[test]
fn scoped_dir_differs_when_only_repo_differs() {
    let f = fixture();
    let other = second_repo(&f);
    let a = known(resolve_with(uid("1000"), &f.main), "a");
    let b = known(resolve_with(uid("1000"), &other), "b");
    assert_eq!(a.user(), b.user(), "前提: user は同じ");
    let base = Path::new("/base");
    assert_ne!(scoped_dir(base, &a), scoped_dir(base, &b));
}

#[test]
fn scoped_dir_is_stable_between_main_and_linked_worktree() {
    let f = fixture();
    let a = known(resolve_with(uid("1000"), &f.main), "main");
    let b = known(resolve_with(uid("1000"), &f.linked), "linked");
    let base = Path::new("/base");
    assert_eq!(scoped_dir(base, &a), scoped_dir(base, &b));
}

#[test]
fn scoped_dir_components_are_single_segments_under_base() {
    let f = fixture();
    let s = known(resolve_with(uid("1000"), &f.main), "scope");
    for part in [s.user().as_str(), s.repo().as_str()] {
        assert!(!part.is_empty());
        assert!(!part.contains('/'), "must be a single path segment: {part}");
        assert!(part != "." && part != "..");
    }
    let base = Path::new("/base");
    assert!(scoped_dir(base, &s).starts_with(base));
}

// ---- acceptance 6: 既定 user source は /proc/self/status の Uid: 行 ----

#[cfg(target_os = "linux")]
#[test]
fn default_user_is_real_uid_from_proc_self_status() {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    let line = status
        .lines()
        .find(|l| l.starts_with("Uid:"))
        .expect("Uid: line");
    // 第 1 値 = real uid（effective ではない）。
    let real = line.split_whitespace().nth(1).expect("real uid field");
    assert!(real.chars().all(|c| c.is_ascii_digit()), "numeric: {real}");

    let f = fixture();
    let s = known(resolve(&f.main), "default resolve");
    assert_eq!(s.user().as_str(), real);
    // 対照: resolve_with は既定 source を使わず注入値を使う。
    let injected = known(resolve_with(uid("not-the-real-uid"), &f.main), "injected");
    assert_ne!(injected.user(), s.user());
    assert_eq!(injected.repo(), s.repo());
}

#[test]
fn resolve_outside_git_is_undetermined_with_default_user_source() {
    let outside = tempfile::tempdir().unwrap();
    let probe = git(outside.path(), &["rev-parse", "--is-inside-work-tree"]);
    assert!(!probe.status.success(), "precondition: outside git");
    assert_undetermined(resolve(outside.path()), "resolve outside git");
}

#[test]
fn user_id_and_repo_key_are_comparable_and_expose_str() {
    let a = UserId::new("1000");
    assert_eq!(a, UserId::new("1000"));
    assert_ne!(a, UserId::new("1001"));
    assert_eq!(a.as_str(), "1000");
    let _ = format!("{a:?}");
    fn traits<T: PartialEq + std::fmt::Debug>() {}
    traits::<RepoKey>();
}
