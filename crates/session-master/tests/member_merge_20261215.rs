#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-15): user ruling 「member に戻す」 — a session-master MEMBER may
//! merge into main again (reverses ruling 2026-12-13). The only exception: while
//! the master is preparing a push (queue has kind=push, status=in_progress) a
//! member's main merge is denied and queued as kind=merge. Queue unreadable =
//! undetermined -> deny, NOT enqueued (b770b76d). Push / rollout stay
//! master-only (controls). "Preparing a push" is an AI design decision
//! (reversible), not a user quote.
//!
//! Assertions in tests/backlog_20261213_sm_member_main_merge.rs that conflict
//! with this ruling (the implementer must update them, with justification):
//! member_plain_merge_in_main_tree_is_not_allowed,
//! member_merge_no_ff_in_main_tree_is_not_allowed,
//! member_dash_c_main_merge_from_worktree_is_not_allowed,
//! member_cd_main_then_merge_is_not_allowed,
//! member_git_dir_main_merge_is_not_allowed,
//! member_merge_continue_in_main_tree_is_not_allowed (all assert deny/ask on an
//! idle queue; they must become allow, or be moved under a push-in-progress
//! fixture). Also tests/gate_bash.rs `member_merge_depends_on_checked_out_branch`
//! (main-tree half asserts deny). Still valid: member_update_ref_main_is_not_allowed
//! (update-ref is not a merge), the two control_* tests.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn queue(sb: &Sandbox) -> Vec<serde_json::Value> {
    sb.status("A", NOW + 1)["queue"].as_array().unwrap().clone()
}

fn restrictive(o: &Out) -> bool {
    is_deny(o) || o.stdout.contains("\"ask\"")
}

fn merge_items(sb: &Sandbox) -> usize {
    queue(sb).iter().filter(|i| i["kind"] == "merge").count()
}

/// Member B enqueues a push, master A takes it: queue has push/in_progress.
fn push_in_progress(sb: &Sandbox) {
    let o = sb.gate_bash("B", &sb.repo, "git push origin main", NOW);
    assert!(is_deny(&o), "setup: member push must be queued: {}", o.stdout);
    let n = sb.sm(&["next"], "A", NOW + 2);
    assert_eq!(n.code, 0, "setup next: {}", n.stderr);
    let q = queue(sb);
    assert!(
        q.iter().any(|i| i["kind"] == "push" && i["status"] == "in_progress"),
        "setup: no in_progress push: {q:?}"
    );
}

#[test]
#[ignore = "RED: member merge 2026-12-15 - member -C <main> merge must be allowed on an idle queue"]
fn member_dash_c_main_merge_allowed_idle() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let cmd = format!("git -C {} merge --no-ff feature", sb.repo.display());
    let o = sb.gate_bash("B", &wt, &cmd, NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!restrictive(&o), "member merge denied on idle queue: {}", o.stdout);
    assert_eq!(merge_items(&sb), 0, "allowed merge must not be enqueued");
}

#[test]
#[ignore = "RED: member merge 2026-12-15 - member merge with cwd=main must be allowed on an idle queue"]
fn member_cwd_main_merge_allowed_idle() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "git merge --no-ff feature", NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!restrictive(&o), "member merge denied on idle queue: {}", o.stdout);
    assert_eq!(merge_items(&sb), 0);
}

#[test]
#[ignore = "RED: member merge 2026-12-15 - member cd <main> && git merge must be allowed on an idle queue"]
fn member_cd_main_merge_allowed_idle() {
    let sb = Sandbox::new();
    let wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let cmd = format!("cd {} && git merge feature", sb.repo.display());
    let o = sb.gate_bash("B", &wt, &cmd, NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!restrictive(&o), "member merge denied on idle queue: {}", o.stdout);
    assert_eq!(merge_items(&sb), 0);
}

#[test]
#[ignore = "RED: member merge 2026-12-15 - main merge while master push is in_progress must be denied and queued as kind=merge"]
fn member_main_merge_denied_and_queued_while_push_in_progress() {
    let sb = Sandbox::new();
    sb.master_and_member();
    push_in_progress(&sb);
    let o = sb.gate_bash("B", &sb.repo, "git merge --no-ff feature", NOW + 3);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(is_deny(&o), "merge during push prep must be denied: {}", o.stdout);
    assert_eq!(merge_items(&sb), 1, "must be enqueued as kind=merge: {:?}", queue(&sb));
}

#[test]
#[ignore = "RED: member merge 2026-12-15 - a merely pending push must not block member merges"]
fn member_main_merge_allowed_while_push_only_pending() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let p = sb.gate_bash("B", &sb.repo, "git push origin main", NOW);
    assert!(is_deny(&p), "setup: {}", p.stdout);
    let q = queue(&sb);
    assert!(q.iter().any(|i| i["kind"] == "push" && i["status"] == "pending"));
    let o = sb.gate_bash("B", &sb.repo, "git merge --no-ff feature", NOW + 3);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!restrictive(&o), "pending push must not block merge: {}", o.stdout);
    assert_eq!(merge_items(&sb), 0);
}

#[test]
#[ignore = "RED: member merge 2026-12-15 - unreadable queue: deny and do NOT enqueue"]
fn member_main_merge_unreadable_queue_denied_not_enqueued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let groups = sb.home.join("sm").join("groups");
    let mut state = None;
    for e in std::fs::read_dir(&groups).unwrap() {
        let p = e.unwrap().path().join("state.json");
        if p.exists() {
            state = Some(p);
        }
    }
    let state = state.expect("state.json");
    let before = std::fs::read_to_string(&state).unwrap();
    std::fs::write(&state, "{ not json").unwrap();
    let o = sb.gate_bash("B", &sb.repo, "git merge --no-ff feature", NOW + 3);
    assert!(restrictive(&o), "undetermined must deny/ask: {}", o.stdout);
    // not enqueued: state file must not have grown a merge item (still garbage
    // or untouched), and restoring the original shows no merge item.
    let after = std::fs::read_to_string(&state).unwrap();
    assert!(
        !after.contains("\"merge\""),
        "undetermined deny was enqueued: {after}"
    );
    std::fs::write(&state, before).unwrap();
    assert_eq!(merge_items(&sb), 0);
}

#[test]
fn control_member_push_still_denied_and_queued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "git push origin main", NOW);
    assert!(is_deny(&o), "{}", o.stdout);
    assert_eq!(
        queue(&sb).iter().filter(|i| i["kind"] == "push").count(),
        1
    );
}

#[test]
fn control_member_rollout_still_denied_and_queued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "scripts/rollout-plugins.sh", NOW);
    assert!(is_deny(&o), "{}", o.stdout);
    assert_eq!(
        queue(&sb).iter().filter(|i| i["kind"] == "rollout").count(),
        1,
        "{:?}",
        queue(&sb)
    );
}
