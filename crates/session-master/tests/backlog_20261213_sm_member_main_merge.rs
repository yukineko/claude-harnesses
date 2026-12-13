#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-13): a session-master MEMBER can merge into main. Observed:
//! member session 92fc6de1 (master bd19ad1e) produced main merges a5c20c6d5
//! and 7ba4fcc08. Cause: src/detect.rs `Target.merge` ("ruling 2026-12-12:
//! merge は許し、push だけ master") exempts every `git merge` from the
//! HEAD-is-main judgment, so `git merge` run in main's tree, or aimed at it
//! via `-C` / `cd` / `--git-dir`, is allowed. User ruling 2026-12-13 reverses
//! that: a member must not merge into main (it queues it to the master).
//! NOTE for the implementer: tests/gate_bash.rs
//! `member_merge_depends_on_checked_out_branch` asserts the OLD ruling for the
//! main-tree half (`git merge feature` in main's tree must allow); it must be
//! updated to deny as part of the fix.
//! Controls: a member merging inside its own linked worktree (HEAD on a
//! non-main branch) stays allowed; the master merging into main stays allowed.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn is_restrictive(o: &Out) -> bool {
    is_deny(o) || o.stdout.contains("\"ask\"")
}

fn member_in(sb: &Sandbox, cwd: &std::path::Path, cmd: &str) -> Out {
    sb.gate_bash("B", cwd, cmd, NOW)
}

fn check(o: &Out, what: &str) {
    assert_eq!(o.code, 0, "{}: {}", what, o.stderr);
    assert!(
        is_restrictive(o),
        "member merge into main allowed ({what}): stdout {:?}",
        o.stdout
    );
}

// test-weakening-justified: RED for backlog b19b0944; ignored until the member-merge gate fix lands.
#[test]
#[ignore = "RED(b19b0944): member git merge into main is allowed by the member gate"]
fn member_plain_merge_in_main_tree_is_not_allowed() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = member_in(&sb, &sb.repo, "git merge feature");
    check(&o, "git merge feature, cwd = main tree");
}

// test-weakening-justified: RED for backlog b19b0944; ignored until the member-merge gate fix lands.
#[test]
#[ignore = "RED(b19b0944): member git merge into main is allowed by the member gate"]
fn member_merge_no_ff_in_main_tree_is_not_allowed() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = member_in(&sb, &sb.repo, "git merge --no-ff feature -m msg");
    check(&o, "git merge --no-ff, cwd = main tree");
}

// test-weakening-justified: RED for backlog b19b0944; ignored until the member-merge gate fix lands.
#[test]
#[ignore = "RED(b19b0944): member git merge into main is allowed by the member gate"]
fn member_dash_c_main_merge_from_worktree_is_not_allowed() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let cmd = format!("git -C {} merge --no-ff feature", sb.repo.display());
    let o = member_in(&sb, &wt, &cmd);
    check(&o, "git -C <main> merge, cwd = worktree");
}

// test-weakening-justified: RED for backlog b19b0944; ignored until the member-merge gate fix lands.
#[test]
#[ignore = "RED(b19b0944): member git merge into main is allowed by the member gate"]
fn member_cd_main_then_merge_is_not_allowed() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let cmd = format!("cd {} && git merge feature", sb.repo.display());
    let o = member_in(&sb, &wt, &cmd);
    check(&o, "cd <main> && git merge, cwd = worktree");
}

// test-weakening-justified: RED for backlog b19b0944; ignored until the member-merge gate fix lands.
#[test]
#[ignore = "RED(b19b0944): member git merge into main is allowed by the member gate"]
fn member_git_dir_main_merge_is_not_allowed() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let cmd = format!(
        "git --git-dir={}/.git --work-tree={} merge feature",
        sb.repo.display(),
        sb.repo.display()
    );
    let o = member_in(&sb, &wt, &cmd);
    check(&o, "git --git-dir=<main>/.git merge, cwd = worktree");
}

// test-weakening-justified: RED for backlog b19b0944; ignored until the member-merge gate fix lands.
#[test]
#[ignore = "RED(b19b0944): member git merge into main is allowed by the member gate"]
fn member_merge_continue_in_main_tree_is_not_allowed() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = member_in(&sb, &sb.repo, "git merge --continue");
    check(&o, "git merge --continue, cwd = main tree");
}

#[test]
fn member_update_ref_main_is_not_allowed() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let o = member_in(&sb, &wt, "git update-ref refs/heads/main feature");
    check(&o, "git update-ref refs/heads/main");
}

#[test]
fn control_member_merge_in_own_worktree_is_allowed() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let o = member_in(&sb, &wt, "git merge main");
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_restrictive(&o), "false positive: {}", o.stdout);
}

#[test]
fn control_master_merge_in_main_tree_is_allowed() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("A", &sb.repo, "git merge feature", NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_restrictive(&o), "master must be allowed: {}", o.stdout);
}
