#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Member main merge (backlog b19b0944). History:
//! * 2026-12-13: user ruling made a member's `git merge` into main master-only
//!   (observed: member session 92fc6de1 produced main merges a5c20c6d5 and
//!   7ba4fcc08 under the 2026-12-12 "merge は許し" rule).
//! * 2026-12-15 (docs/rulings.md): 「pushはmasterのみ、mergeは各sessionで
//!   やる」. A member's main merge became ALLOWED, with one exception (an AI
//!   design decision, not a user quote): deny + enqueue as kind=merge while the
//!   master queue held a kind=push item with status in_progress.
//! * 2026-12-24: user ruling 「mergeはとめない」「pushとrolloutは禁止したが
//!   mergeは許可しているはず」 — the push-in-progress exception is removed. The
//!   six `*_is_allowed` tests check BOTH states with the same command form:
//!   idle queue -> allowed; push in_progress -> allowed, nothing queued.
//!   Only push and rollout are stopped.
//!   (Undetermined / unreadable queue is covered by member_merge_20261215.rs.)
//!
//! Controls: a member merging inside its own linked worktree (HEAD on a
//! non-main branch) stays allowed; the master merging into main stays allowed;
//! `git update-ref refs/heads/main` stays denied for a member.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn is_restrictive(o: &Out) -> bool {
    is_deny(o) || o.stdout.contains("\"ask\"")
}

fn member_in(sb: &Sandbox, cwd: &std::path::Path, cmd: &str) -> Out {
    sb.gate_bash("B", cwd, cmd, NOW)
}

fn queue(sb: &Sandbox) -> Vec<serde_json::Value> {
    sb.status("A", NOW + 1)["queue"].as_array().unwrap().clone()
}

fn merge_items(sb: &Sandbox) -> usize {
    queue(sb).iter().filter(|i| i["kind"] == "merge").count()
}

/// Member B enqueues a push, master A takes it: queue has push/in_progress.
fn push_in_progress(sb: &Sandbox) {
    let o = sb.gate_bash("B", &sb.repo, "git push origin main", NOW);
    assert!(
        is_deny(&o),
        "setup: member push must be queued: {}",
        o.stdout
    );
    let n = sb.sm(&["next"], "A", NOW + 2);
    assert_eq!(n.code, 0, "setup next: {}", n.stderr);
    assert!(
        queue(sb)
            .iter()
            .any(|i| i["kind"] == "push" && i["status"] == "in_progress"),
        "setup: no in_progress push: {:?}",
        queue(sb)
    );
}

/// Idle queue: the member's main merge is allowed and nothing is enqueued.
fn check_idle_allowed(o: &Out, sb: &Sandbox, what: &str) {
    assert_eq!(o.code, 0, "{}: {}", what, o.stderr);
    assert!(
        !is_restrictive(o),
        "member merge into main denied on idle queue ({what}): stdout {:?}",
        o.stdout
    );
    assert_eq!(merge_items(sb), 0, "{what}: idle merge must not be queued");
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
/// Push in progress: the same merge is still allowed and nothing is enqueued.
fn check_allowed_during_push(o: &Out, sb: &Sandbox, queued_before: usize, what: &str) {
    assert_eq!(o.code, 0, "{}: {}", what, o.stderr);
    assert!(
        !is_restrictive(o),
        "member merge into main denied during push in_progress ({what}): stdout {:?}",
        o.stdout
    );
    assert_eq!(
        merge_items(sb),
        0,
        "{what}: merge during push must not be queued: {:?}",
        queue(sb)
    );
    assert_eq!(
        queue(sb).len(),
        queued_before,
        "{what}: queue must not grow: {:?}",
        queue(sb)
    );
}

fn both<F>(what: &str, needs_worktree: bool, cmd_of: F)
where
    F: Fn(&Sandbox) -> String,
{
    for during_push in [false, true] {
        let sb = Sandbox::new();
        let cwd = if needs_worktree {
            sb.worktree("wt-feature", "feature")
        } else {
            sb.repo.clone()
        };
        sb.master_and_member();
        let cmd = cmd_of(&sb);
        if during_push {
            push_in_progress(&sb);
            let queued_before = queue(&sb).len();
            let o = sb.gate_bash("B", &cwd, &cmd, NOW + 3);
            check_allowed_during_push(&o, &sb, queued_before, what);
        } else {
            let o = member_in(&sb, &cwd, &cmd);
            check_idle_allowed(&o, &sb, what);
        }
    }
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
#[test]
fn member_plain_merge_in_main_tree_is_allowed() {
    both("git merge feature, cwd = main tree", false, |_| {
        "git merge feature".to_string()
    });
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
#[test]
fn member_merge_no_ff_in_main_tree_is_allowed() {
    both("git merge --no-ff, cwd = main tree", false, |_| {
        "git merge --no-ff feature -m msg".to_string()
    });
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
#[test]
fn member_dash_c_main_merge_from_worktree_is_allowed() {
    both("git -C <main> merge, cwd = worktree", true, |sb| {
        format!("git -C {} merge --no-ff feature", sb.repo.display())
    });
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
#[test]
fn member_cd_main_then_merge_is_allowed() {
    both("cd <main> && git merge, cwd = worktree", true, |sb| {
        format!("cd {} && git merge feature", sb.repo.display())
    });
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
#[test]
fn member_git_dir_main_merge_is_allowed() {
    both(
        "git --git-dir=<main>/.git merge, cwd = worktree",
        true,
        |sb| {
            format!(
                "git --git-dir={}/.git --work-tree={} merge feature",
                sb.repo.display(),
                sb.repo.display()
            )
        },
    );
}

// test-weakening-justified: crates/session-master/tests/backlog_20261213_sm_member_main_merge.rs:assertion-removed - superseded by user ruling 2026-12-24 「mergeはとめない」
#[test]
fn member_merge_continue_in_main_tree_is_allowed() {
    both("git merge --continue, cwd = main tree", false, |_| {
        "git merge --continue".to_string()
    });
}

#[test]
fn member_update_ref_main_is_not_allowed() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let o = member_in(&sb, &wt, "git update-ref refs/heads/main feature");
    assert_eq!(o.code, 0, "git update-ref refs/heads/main: {}", o.stderr);
    assert!(
        is_restrictive(&o),
        "member update-ref main allowed: stdout {:?}",
        o.stdout
    );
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
