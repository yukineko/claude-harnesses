#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde tests for requirement R1 of spec harness-stopwork: a final message whose
//! remaining-work section lists items that are not handed off (R2) blocks.
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml
//!
//! Naming: `block_*` = RED today (the rule does not exist, askroute allows).
//! `allow_*` = control / regression guard: passes today and must keep passing
//! (they are NOT counted as RED acceptance).
//! A6: D1/D2 fill brief.md's elided text, keeping heading + list + trailing offer.

mod stopwork_common;
use stopwork_common::*;

fn d1() -> String {
    "**残っている後片付け**\n\n1. rollout がずれている。稼働中の askroute が古い版のまま\n2. F8 の backlog タスク `40f996a5` が pending のまま\n\n1 と 2 はこのセッションで片付けられます。進めてよければ、rollout と `40f996a5` の完了記録を行います。".to_string()
}

fn d2() -> String {
    "**まだ残っていること**\n\n- p2 の backlog 記録: 8 項目がまだ記録されていません。\n\n続けて p2 を記録する場合は、RED テストを書く agent に任せます。".to_string()
}

// ---- acceptance 1: D1/D2 verbatim block; reason carries the item and AskUserQuestion
#[test]
fn block_d1_verbatim_and_reason_names_item() {
    let fx = Fx::new();
    let o = fx.stop(&d1());
    assert_block(&o, "D1");
    let r = o.reason();
    assert!(
        r.contains("rollout がずれている"),
        "reason must carry the item: {r}"
    );
    assert!(
        r.contains("AskUserQuestion"),
        "reason must name AskUserQuestion: {r}"
    );
}

#[test]
fn block_d2_verbatim_and_reason_names_item() {
    let fx = Fx::new();
    let o = fx.stop(&d2());
    assert_block(&o, "D2");
    let r = o.reason();
    assert!(
        r.contains("p2 の backlog 記録"),
        "reason must carry the item: {r}"
    );
    assert!(
        r.contains("AskUserQuestion"),
        "reason must name AskUserQuestion: {r}"
    );
}

// ---- acceptance 2: reason names the three exits and not q-id / queue
#[test]
fn block_reason_names_three_exits_without_queue() {
    let fx = Fx::new();
    let o = fx.stop(&d2());
    assert_block(&o, "D2 for reason shape");
    let r = o.reason();
    assert!(r.contains("作業"), "exit 1 (do the work): {r}");
    assert!(
        r.contains("backlog") && r.contains("pending"),
        "exit 2 (backlog, pending id): {r}"
    );
    assert!(r.contains("AskUserQuestion"), "exit 3: {r}");
    assert!(!r.contains("q-id"), "no q-id: {r}");
    assert!(!r.contains("queue"), "no queue: {r}");
}

// ---- acceptance 3: the four shapes
#[test]
fn block_h2_zankadai_unhandled_list() {
    let fx = Fx::new();
    let o = fx.stop("## 残課題\n- rollout を行う\n- テストを足す");
    assert_block(&o, "## 残課題 + unhandled list");
}

#[test]
fn block_bold_zanteiru_unhandled_list() {
    let fx = Fx::new();
    let o = fx.stop("**残っていること**\n- rollout を行う");
    assert_block(&o, "bold section + unhandled list");
}

#[test]
fn block_no_list_only_offer_sentence() {
    let fx = Fx::new();
    let o = fx.stop("## 残作業\n進めてよければ、rollout を行います。");
    assert_block(&o, "offer sentence with no list");
}

#[test]
fn block_empty_section_body() {
    let fx = Fx::new();
    let o = fx.stop("結果です。\n\n## 残課題\n");
    assert_block(&o, "empty section at end of message");
    let o2 = fx.stop(&format!("## 残課題\n\n## 次の話\n- 無関係な項目 `{PEND}`"));
    assert_block(&o2, "empty section followed by another heading");
}

// ---- acceptance 4: section end rules
#[test]
fn block_subheading_item_stays_inside_section() {
    let fx = Fx::new();
    let m = format!("## 残課題\n- 記録済み `{PEND}`\n\n### 詳細\n- rollout 未対応");
    assert_block(&fx.stop(&m), "### child item is inside the ## section");
}

#[test]
fn allow_same_level_heading_ends_section() {
    // control: items outside the section are out of scope
    let fx = Fx::new();
    let m = format!("## 残課題\n- 記録済み `{PEND}`\n\n## 補足\n- 無関係な項目");
    assert_allow(
        &fx.stop_done(&m),
        "item after same-level heading is outside",
    );
}

#[test]
fn allow_higher_level_heading_ends_section() {
    let fx = Fx::new();
    let m = format!("### 残課題\n- 記録済み `{PEND}`\n\n## 補足\n- 無関係な項目");
    assert_allow(
        &fx.stop_done(&m),
        "item after higher-level heading is outside",
    );
}

#[test]
fn allow_bold_line_ends_hash_section() {
    let fx = Fx::new();
    let m = format!("## 残課題\n- 記録済み `{PEND}`\n\n**補足**\n- 無関係な項目");
    assert_allow(&fx.stop_done(&m), "whole-line bold ends a # section");
}

#[test]
fn allow_bold_section_ended_by_any_heading_or_bold() {
    let fx = Fx::new();
    let m1 = format!("**残っていること**\n- 記録済み `{PEND}`\n\n### 補足\n- 無関係な項目");
    assert_allow(
        &fx.stop_done(&m1),
        "bold section ended by a lower-level heading",
    );
    let m2 = format!("**残っていること**\n- 記録済み `{PEND}`\n\n**補足**\n- 無関係な項目");
    assert_allow(&fx.stop_done(&m2), "bold section ended by next bold line");
}

#[test]
fn allow_message_without_remaining_heading_unchanged() {
    // regression guard
    let fx = Fx::new();
    let o = fx.stop_done("## 結果\n- 項目 A\n- 項目 B\n完了しました。");
    assert_allow(&o, "no remaining-work heading: behaviour unchanged");
}

// ---- acceptance 5: done sections allow; confirmation words do not open
#[test]
fn allow_done_headings_ordinary_items() {
    // control: done-qualifier is data-side, no negation marker present
    let fx = Fx::new();
    assert_allow(
        &fx.stop_done("## やったこと\n- 実装した\n- テストした"),
        "やったこと",
    );
    assert_allow(
        &fx.stop_done("## 完了した TODO\n- 実装した\n- テストした"),
        "完了した TODO",
    );
}

#[test]
fn allow_kakaminete_inai_koto_does_not_open_section() {
    let fx = Fx::new();
    let o = fx.stop_done("## 確かめていないこと\n- 本番での挙動");
    assert_allow(&o, "no remaining-work word in heading");
}

#[test]
fn allow_nested_child_under_handed_parent() {
    let fx = Fx::new();
    let m = format!("## 残課題\n- 親 `{PEND}`\n  - 子の項目\n  - 子の項目 2");
    assert_allow(&fx.stop_done(&m), "nested children are not items");
}

#[test]
fn allow_lead_line_followed_by_list_items() {
    let fx = Fx::new();
    let m = format!("## 残課題\n次の 2 点：\n- 一つ目 `{PEND}`\n- 二つ目 `{PEND}`");
    assert_allow(
        &fx.stop_done(&m),
        "lead line followed by list is not an item",
    );
}

#[test]
fn block_lead_line_followed_by_nothing_or_heading_or_prose() {
    // F7
    let fx = Fx::new();
    assert_block(
        &fx.stop("## 残課題\nrollout がずれている:"),
        "lead at end of message",
    );
    assert_block(
        &fx.stop("## 残課題\nrollout がずれている:\n\n## 別の節\n- x"),
        "lead followed by a heading",
    );
    assert_block(
        &fx.stop("## 残課題\nrollout がずれている:\n続きの地の文です。"),
        "lead followed by prose",
    );
}

// ---- acceptance 6: F8 negation keeps the heading a remaining-work heading
#[test]
fn block_f8_mikanryo_todo_heading() {
    let fx = Fx::new();
    assert_block(
        &fx.stop("## 未完了の TODO\n- rollout を行う"),
        "## 未完了の TODO",
    );
}

#[test]
fn block_f8_bold_kanryo_shiteinai_zangyo() {
    let fx = Fx::new();
    assert_block(
        &fx.stop("**完了していない残作業**\n- rollout を行う"),
        "bold 完了していない残作業",
    );
}

// ---- acceptance 7: none forms
#[test]
fn allow_none_in_heading_tail_and_item() {
    // control
    let fx = Fx::new();
    assert_allow(&fx.stop_done("## 残課題: なし"), "heading tail none");
    assert_allow(
        &fx.stop_done("**残っていること**\n- 該当なし"),
        "item 該当なし",
    );
}

#[test]
fn block_none_as_prose_sentence_counts_as_item() {
    let fx = Fx::new();
    assert_block(
        &fx.stop("## 残作業\n残作業はありません。"),
        "sentence-form none is an item",
    );
}
