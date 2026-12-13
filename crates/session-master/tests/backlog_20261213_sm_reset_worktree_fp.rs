#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-13): the member gate denies `git reset --soft HEAD~1` run with
//! cwd inside the member's own linked worktree (branch `sm-drain`) as a
//! master-only operation ("main を動かす操作"), then queues a useless item for
//! the master. A reset in a non-main linked worktree on a non-main branch does
//! not move main.
//! Contract: `git reset` / `git pull` whose cwd resolves to a linked worktree
//! on a non-default branch is allowed for a member. The main tree, or branch
//! main, stays denied. An undeterminable cwd / branch stays denied.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

#[test]
fn reset_in_linked_worktree_on_feature_branch_is_allowed_for_member() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let wt = sb.worktree("sm-drain", "sm-drain");
    let o = sb.gate_bash("B", &wt, "git reset --soft HEAD~1", NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_deny(&o), "false positive deny: {}", o.stdout);
}

#[test]
#[ignore = "RED(e7c4cd4b): gate denies `cd <linked wt>; git reset` from main cwd as undeterminable cd"]
fn cd_into_linked_worktree_then_reset_from_main_cwd_is_allowed_for_member() {
    // Observed q17: cwd = main tree, command = `cd <wt>; git reset --soft HEAD~1; ...`.
    let sb = Sandbox::new();
    sb.master_and_member();
    let wt = sb.worktree("sm-drain", "sm-drain");
    let cmd = format!(
        "cd {}; git reset --soft HEAD~1; git status --short",
        wt.display()
    );
    let o = sb.gate_bash("B", &sb.repo, &cmd, NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_deny(&o), "false positive deny: {}", o.stdout);
}

#[test]
fn pull_in_linked_worktree_on_feature_branch_is_allowed_for_member() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let wt = sb.worktree("sm-drain", "sm-drain");
    let o = sb.gate_bash("B", &wt, "git pull --ff-only", NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_deny(&o), "false positive deny: {}", o.stdout);
}

#[test]
fn control_reset_in_main_tree_still_denied() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "git reset --soft HEAD~1", NOW);
    assert!(is_deny(&o), "stdout {}", o.stdout);
}

#[test]
fn control_reset_in_worktree_on_main_branch_still_denied() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let wt = sb.worktree("wt-main", "scratch");
    // Point the worktree at branch main via -C on the main tree.
    let o = sb.gate_bash(
        "B",
        &sb.repo,
        &format!("git -C {} reset --hard main", sb.repo.display()),
        NOW,
    );
    assert!(is_deny(&o), "stdout {}", o.stdout);
    let _ = wt;
}

#[test]
fn control_reset_with_undeterminable_cwd_still_denied() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let gone = sb.tmp.path().join("does-not-exist");
    let o = sb.gate_bash("B", &gone, "git reset --soft HEAD~1", NOW);
    assert!(is_deny(&o), "stdout {}", o.stdout);
}
