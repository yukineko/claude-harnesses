#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §6 tests 1-2, adapted to §8 (the want store is the
//! git-tracked `.backlog/wants.toml`, written from a linked worktree).
//! Observable behaviour only: exit codes, stdout, files on disk.

mod want_support;
use want_support::*;

#[test]
fn add_writes_captured_without_repro_test() {
    let fx = fixture();
    let (code, out, err) = want_add(&fx, &fx.linked, "make the thing faster");
    assert_eq!(
        code, 0,
        "want add needs no repro test; out={out:?} err={err:?}"
    );

    let (code, out, err) = want_list(&fx, &fx.linked);
    assert_eq!(code, 0, "want list must succeed; out={out:?} err={err:?}");
    let line = out
        .lines()
        .find(|l| l.contains("make the thing faster"))
        .unwrap_or_else(|| panic!("added want must be listed; out={out:?}"));
    assert!(
        line.contains("captured"),
        "a freshly added want is in state `captured`; line={line:?}"
    );
}

#[test]
fn add_is_independent_of_issue_store() {
    let fx = fixture();
    let tasks_before = std::fs::read(tasks_path(&fx.linked)).unwrap();
    assert_eq!(tasks_before, super_seed());

    let (code, out, err) = want_add(&fx, &fx.linked, "independent want");
    assert_eq!(code, 0, "want add must succeed; out={out:?} err={err:?}");

    assert_eq!(
        std::fs::read(tasks_path(&fx.linked)).unwrap(),
        tasks_before,
        "want add must not touch tasks.toml"
    );
    let wants = std::fs::read_to_string(wants_path(&fx.linked))
        .expect("want add must create .backlog/wants.toml in the worktree");
    assert!(
        wants.contains("independent want"),
        "wants.toml must hold the want: {wants}"
    );
    // wants.toml is a new path relative to HEAD; tasks.toml is not reported changed.
    let status = git(
        &fx.linked,
        &["status", "--porcelain", "--untracked-files=all"],
    );
    assert!(
        status.contains(".backlog/wants.toml"),
        "wants.toml must show as changed: {status:?}"
    );
    assert!(
        !status.contains("tasks.toml"),
        "tasks.toml must not show as changed: {status:?}"
    );
}

fn super_seed() -> Vec<u8> {
    SEED_TASKS.as_bytes().to_vec()
}
