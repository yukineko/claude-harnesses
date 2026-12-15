#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde tests for requirement R3 of spec harness-stopwork: the new rule is
//! fail-closed when undeterminable, and neither records nor consumes askroute's
//! shared re-entry marker (unbounded; no marker).
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml
//!
//! `block_*` = RED today. `allow_*` / `regression_*` = guards that pass today
//! and must keep passing (not counted as RED acceptance).

mod stopwork_common;
use stopwork_common::*;

fn cited() -> String {
    format!("## 残課題\n- 記録 `{PEND}`")
}

fn assert_undetermined_reason(o: &Out) {
    let r = o.reason().to_lowercase();
    assert!(
        r.contains("undetermined") || r.contains("判定"),
        "reason must say it is undetermined: {}",
        o.reason()
    );
    assert!(
        o.reason().contains("backlog") || r.contains("remaining") || o.reason().contains("残"),
        "reason must be about the remaining-work rule, not an unrelated block: {}",
        o.reason()
    );
}

// ---- acceptance 1: undeterminable store / cwd => block
#[test]
fn block_cwd_repo_without_backlog_store() {
    let fx = Fx::new();
    let bare = tempfile::tempdir().unwrap();
    git_init(bare.path());
    let m = cited();
    let o = fx.run(
        &m,
        Some(bare.path()),
        false,
        Some(fx.transcript_plain(&m)),
        None,
    );
    assert_block(&o, "store file missing");
    assert_undetermined_reason(&o);
}

#[test]
fn block_cwd_repo_with_broken_store() {
    let fx = Fx::new();
    let broken = tempfile::tempdir().unwrap();
    git_init(broken.path());
    std::fs::create_dir_all(broken.path().join(".backlog")).unwrap();
    std::fs::write(
        broken.path().join(".backlog").join("tasks.toml"),
        "[[task\nid = = \n",
    )
    .unwrap();
    let m = cited();
    let o = fx.run(
        &m,
        Some(broken.path()),
        false,
        Some(fx.transcript_plain(&m)),
        None,
    );
    assert_block(&o, "store unparseable");
    assert_undetermined_reason(&o);
}

#[test]
fn block_cwd_outside_any_git_repo() {
    let fx = Fx::new();
    let outside = tempfile::tempdir().unwrap();
    let m = cited();
    let o = fx.run(
        &m,
        Some(outside.path()),
        false,
        Some(fx.transcript_plain(&m)),
        None,
    );
    assert_block(&o, "cwd not inside a git repo");
    assert_undetermined_reason(&o);
}

#[test]
fn block_payload_without_cwd() {
    let fx = Fx::new();
    let m = cited();
    let o = fx.run(&m, None, false, Some(fx.transcript_plain(&m)), None);
    assert_block(&o, "payload has no cwd");
    assert_undetermined_reason(&o);
}

// ---- acceptance 2: the no-cwd reason names the three exits
#[test]
fn block_no_cwd_reason_names_three_exits() {
    let fx = Fx::new();
    let m = cited();
    let o = fx.run(&m, None, false, Some(fx.transcript_plain(&m)), None);
    assert_block(&o, "payload has no cwd");
    let r = o.reason();
    assert!(r.contains("作業"), "exit: do the work: {r}");
    assert!(
        r.contains("backlog") && r.contains("pending"),
        "exit: file in backlog, cite pending id: {r}"
    );
    assert!(
        r.contains("AskUserQuestion"),
        "exit: AskUserQuestion as last tool call: {r}"
    );
}

// ---- acceptance 3: re-entry with an existing marker still blocks
#[test]
fn block_reentry_with_marker_and_unhandled_items() {
    let fx = Fx::new();
    fx.write_marker("blocked");
    let m = "## 残課題\n- rollout を行う";
    let o = fx.run(
        m,
        Some(fx.repo.path()),
        true,
        Some(fx.transcript_plain(m)),
        None,
    );
    assert_block(
        &o,
        "stop_hook_active + marker must not release unhandled remaining work",
    );
}

#[test]
fn allow_reentry_with_marker_when_all_items_handed_off() {
    let fx = Fx::new();
    fx.write_marker("blocked");
    let m = done(&cited());
    let o = fx.run(
        &m,
        Some(fx.repo.path()),
        true,
        Some(fx.transcript_plain(&m)),
        None,
    );
    assert_allow(&o, "all handed off");
}

// ---- acceptance 4: marker untouched (NEW-4)
#[test]
fn block_does_not_record_marker() {
    let fx = Fx::new();
    let m = "## 残課題\n- rollout を行う";
    let o = fx.run(
        m,
        Some(fx.repo.path()),
        false,
        Some(fx.transcript_plain(m)),
        None,
    );
    assert_block(&o, "first stop with unhandled item");
    assert!(
        !fx.marker_path().exists(),
        "the new rule must not create the marker"
    );
}

#[test]
fn block_does_not_consume_or_change_existing_marker() {
    let fx = Fx::new();
    fx.write_marker("pre-existing");
    let m = "## 残課題\n- rollout を行う";
    let o = fx.run(
        m,
        Some(fx.repo.path()),
        true,
        Some(fx.transcript_plain(m)),
        None,
    );
    assert_block(&o, "re-entry with unhandled item");
    let c = std::fs::read_to_string(fx.marker_path()).expect("marker must still exist");
    assert_eq!(c, "pre-existing", "marker content must be unchanged");
}

#[test]
fn block_then_prose_question_reentry_uses_existing_rule() {
    let fx = Fx::new();
    let m1 = "## 残課題\n- rollout を行う";
    let o1 = fx.run(
        m1,
        Some(fx.repo.path()),
        false,
        Some(fx.transcript_plain(m1)),
        None,
    );
    assert_block(&o1, "step 1: new rule blocks");
    // step 2: re-entry, final message is a prose question with no AskUserQuestion.
    // The new rule left no marker, so the existing rule blocks (it is not released).
    let m2 = "どちらの方式で進めますか？";
    let o2 = fx.run(
        m2,
        Some(fx.repo.path()),
        true,
        Some(fx.transcript_plain(m2)),
        None,
    );
    assert_block(&o2, "step 2: existing question rule applies");
}

// ---- acceptance 5: regression guards
#[test]
fn regression_question_rule_reentry_with_marker_allows() {
    let fx = Fx::new();
    let m = "どちらの方式で進めますか？";
    // first stop: blocked by the existing rule, marker recorded
    let o1 = fx.run(
        m,
        Some(fx.repo.path()),
        false,
        Some(fx.transcript_plain(m)),
        None,
    );
    assert_block(&o1, "existing rule first stop");
    assert!(
        fx.marker_path().exists(),
        "existing rule records its marker"
    );
    let o2 = fx.run(
        m,
        Some(fx.repo.path()),
        true,
        Some(fx.transcript_plain(m)),
        None,
    );
    assert_allow(&o2, "existing rule re-entry with marker is bounded");
}

#[test]
fn regression_unclosed_fence_with_remaining_heading_blocks() {
    let fx = Fx::new();
    let m = format!("## 残課題\n- 記録 `{PEND}`\n\n```\nコード\n");
    assert_block(
        &fx.stop(&m),
        "unclosed ``` fence stays undetermined => block",
    );
}

#[test]
fn regression_unclosed_corner_bracket_with_remaining_heading_blocks() {
    let fx = Fx::new();
    let m = format!("## 残課題\n- 記録 `{PEND}`\n\n「閉じていない引用");
    assert_block(&fx.stop(&m), "unclosed 「 stays undetermined => block");
}
