#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde tests for requirement R2 of spec harness-stopwork: an item is handed off
//! only by a backtick-quoted 8-hex backlog id that resolves to a `pending` task
//! (payload cwd store, pinned store_dir, or the main working tree's store).
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml
//!
//! `block_*` = RED today (askroute allows everything of this shape).
//! `allow_*` = control: passes today (no rule exists) and must keep passing;
//! it only becomes a real check once the matching `block_*` exists.

mod stopwork_common;
use stopwork_common::*;

fn section(item: &str) -> String {
    format!("## 残課題\n- {item}")
}

// ---- acceptance 1: id only inside backticks counts (raw text, F1)
#[test]
fn allow_pending_id_in_backticks_handles_item() {
    let fx = Fx::new();
    let o = fx.stop_done(&section(&format!("p2 の記録 `{PEND}`")));
    assert_allow(&o, "pending id in backticks");
}

#[test]
fn block_unknown_id_in_backticks_is_not_handed_off() {
    // counterpart of the above: same shape, id resolves nowhere
    let fx = Fx::new();
    let o = fx.stop(&section(&format!("p2 の記録 `{GHOST}`")));
    assert_block(&o, "id in no store");
    assert!(
        o.reason().contains(GHOST),
        "reason must show the unresolved id: {}",
        o.reason()
    );
}

// ---- acceptance 2: negatives
#[test]
fn block_commit_sha_in_backticks() {
    let fx = Fx::new();
    let o = fx.stop(&section("修正は `fec2347c7` で入っています"));
    assert_block(&o, "commit sha is not a backlog id");
}

#[test]
fn block_done_status_task_id() {
    let fx = Fx::new();
    let o = fx.stop(&section(&format!("記録 `{DONE}`")));
    assert_block(&o, "task with status done is not a hand-off");
}

#[test]
fn block_bare_8hex_without_backticks() {
    let fx = Fx::new();
    let o = fx.stop(&section(&format!("記録 {PEND}")));
    assert_block(&o, "8hex without backticks");
}

#[test]
fn block_7hex_in_backticks() {
    let fx = Fx::new();
    let seven = &PEND[..7];
    let o = fx.stop(&section(&format!("記録 `{seven}`")));
    assert_block(&o, "7hex is not an id");
}

#[test]
fn block_master_or_other_session_only_items() {
    let fx = Fx::new();
    assert_block(&fx.stop(&section("master が対応します")), "master が");
    assert_block(
        &fx.stop(&section("別セッションで対応します")),
        "別セッション",
    );
}

#[test]
fn block_backticked_queue_id_only() {
    let fx = Fx::new();
    assert_block(
        &fx.stop(&section("master queue に積みました `q1`")),
        "q-id no longer hands off",
    );
}

// ---- acceptance 3: nested children covered by handed parent
#[test]
fn allow_nested_children_under_handed_parent() {
    let fx = Fx::new();
    let m = format!("## 残課題\n- 親 `{PEND}`\n  - 子 1\n  - 子 2\n    - 孫");
    assert_allow(&fx.stop_done(&m), "children are covered");
}

#[test]
fn block_second_toplevel_item_unhandled_next_to_handed_one() {
    // pairs with the allow above: only the children are covered, not siblings
    let fx = Fx::new();
    let m = format!("## 残課題\n- 親 `{PEND}`\n  - 子 1\n- 別の項目 (未記録)");
    assert_block(&fx.stop(&m), "sibling top-level item is not covered");
}

// ---- acceptance 4: main working tree store
fn linked_worktree(fx: &Fx) -> std::path::PathBuf {
    // main repo = fx.repo (store has PEND pending). Commit, then add a linked worktree.
    git(
        fx.repo.path(),
        &["commit", "-q", "--allow-empty", "-m", "init"],
    );
    let wt = fx.neutral.path().join("wt");
    git(
        fx.repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            wt.to_str().unwrap(),
            "-b",
            "wt-branch",
        ],
    );
    // the linked worktree has its own store without PEND
    write_store(&wt, &[("0f0f0f0f", "pending")]);
    wt
}

#[test]
fn allow_id_pending_only_in_main_tree_store_from_linked_worktree() {
    let fx = Fx::new();
    let wt = linked_worktree(&fx);
    let m = done(&section(&format!("記録 `{PEND}`")));
    let o = fx.run(&m, Some(&wt), false, Some(fx.transcript_plain(&m)), None);
    assert_allow(&o, "pending in main working tree store");
}

#[test]
fn block_id_in_neither_linked_worktree_nor_main_store() {
    // counterpart: same fixture, an id in neither store
    let fx = Fx::new();
    let wt = linked_worktree(&fx);
    let m = section(&format!("記録 `{GHOST}`"));
    let o = fx.run(&m, Some(&wt), false, Some(fx.transcript_plain(&m)), None);
    assert_block(&o, "id in neither store");
}

// ---- pinned store_dir (resolution order step 1)
#[test]
fn allow_id_pending_only_in_pinned_store_dir() {
    let fx = Fx::new();
    let pinned = fx.neutral.path().join("pinned-store");
    write_store_in(&pinned, &[(GHOST, "pending")]);
    let cfg = fx.home.path().join(".backlog");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("config.toml"),
        format!("store_dir = \"{}\"\n", pinned.display()),
    )
    .unwrap();
    let m = done(&section(&format!("記録 `{GHOST}`")));
    let o = fx.run(
        &m,
        Some(fx.repo.path()),
        false,
        Some(fx.transcript_plain(&m)),
        None,
    );
    assert_allow(&o, "id pending in the pinned store");
}

#[test]
fn block_same_id_without_pinned_config() {
    // counterpart of the pinned-store test
    let fx = Fx::new();
    let m = section(&format!("記録 `{GHOST}`"));
    assert_block(&fx.stop(&m), "no pin: id is in no store");
}

// ---- acceptance 5: NEW-3 control, payload cwd (not process cwd) is the origin
#[test]
fn block_payload_cwd_decides_not_process_cwd() {
    let fx = Fx::new();
    let empty_repo = tempfile::tempdir().unwrap();
    git_init(empty_repo.path()); // no store at all
    let m = section(&format!("記録 `{PEND}`"));
    // process cwd = the repo where PEND is pending; payload cwd = store-less repo
    let o = fx.run(
        &m,
        Some(empty_repo.path()),
        false,
        Some(fx.transcript_plain(&m)),
        Some(fx.repo.path()),
    );
    assert_block(&o, "must not read the process cwd's store");
}

#[test]
fn allow_process_cwd_irrelevant_when_payload_cwd_has_the_id() {
    // control for the above: swap the roles
    let fx = Fx::new();
    let other = tempfile::tempdir().unwrap();
    git_init(other.path());
    let m = done(&section(&format!("記録 `{PEND}`")));
    let o = fx.run(
        &m,
        Some(fx.repo.path()),
        false,
        Some(fx.transcript_plain(&m)),
        Some(other.path()),
    );
    assert_allow(&o, "payload cwd store has the id");
}

// ---- acceptance 6: AskUserQuestion exemption only when it is the LAST tool_use
const UNHANDLED: &str = "## 残課題\n- rollout を行う";

#[test]
fn allow_askuserquestion_is_last_tool_use() {
    let fx = Fx::new();
    let tr = vec![
        user("お願いします"),
        assistant_ask(),
        assistant_text(&done(UNHANDLED)),
    ];
    let o = fx.run(
        &done(UNHANDLED),
        Some(fx.repo.path()),
        false,
        Some(tr),
        None,
    );
    assert_allow(&o, "AskUserQuestion last tool call");
}

#[test]
fn block_askuserquestion_early_then_more_tool_calls() {
    let fx = Fx::new();
    let tr = vec![
        user("お願いします"),
        assistant_ask(),
        tool_result("toolu_ask"),
        assistant_bash(),
        tool_result("toolu_bash"),
        assistant_text(UNHANDLED),
    ];
    let o = fx.run(UNHANDLED, Some(fx.repo.path()), false, Some(tr), None);
    assert_block(&o, "a later tool call voids the exemption");
}

// ---- acceptance 7: excluded heading regions; inline code in an item is no excuse
#[test]
fn allow_heading_inside_fence_quote_or_corner_brackets() {
    // controls: the heading itself is excluded, so no section opens
    let fx = Fx::new();
    assert_allow(
        &fx.stop_done("例です。\n\n```\n## 残課題\n- rollout を行う\n```\n"),
        "fenced",
    );
    assert_allow(
        &fx.stop_done("引用です。\n\n> ## 残課題\n> - rollout を行う\n"),
        "blockquote",
    );
    assert_allow(
        &fx.stop_done("見出しは「## 残課題\n- rollout を行う」のように書きます。"),
        "corner brackets",
    );
}

#[test]
fn block_item_with_inline_code_is_still_an_item() {
    let fx = Fx::new();
    let o = fx.stop(&section("`cargo test` を実行する"));
    assert_block(&o, "inline code does not exclude an item");
}
