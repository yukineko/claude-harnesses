// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R9 of spec fde-delegate-all (second half): the SKILL.md states the delegated
//! run and the ONLY stops that remain. Run:
//! `cargo test -p fde --features test-grant-dir --test delegate_all_skill`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! The skill is prose a model reads; a test can only pin the facts, not the
//! wording. Where the spec fixes a literal (the retired heading, the stop-class
//! strings, the command form) the literal is asserted; where it states a
//! meaning ("without asking", "never auto-merged") the test accepts any of a
//! short list of Japanese phrasings and names the list in the failure.
//!
//! Not asserted here: that the model actually obeys the section (prose-only,
//! A17); that `delete` etc. are the ONLY stop words anywhere in the file (the
//! file legitimately mentions them elsewhere); the S7 doc and README.ja.md
//! (R11, written elsewhere).

use std::fs;
use std::path::PathBuf;

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/fde/SKILL.md");
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// `##`-level sections as (heading line, body incl. sub-headings).
fn sections(md: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in md.lines() {
        if line.starts_with("## ") {
            out.push((line.to_string(), String::new()));
        } else if let Some(last) = out.last_mut() {
            last.1.push_str(line);
            last.1.push('\n');
        }
    }
    out
}

fn has_any(hay: &str, alts: &[&str]) -> bool {
    alts.iter().any(|a| hay.contains(a))
}

/// The delegated-run section: the one `##` section that names the delegated
/// push-grant command.
fn run_section(md: &str) -> (String, String) {
    let all: Vec<(String, String)> = sections(md)
        .into_iter()
        .filter(|(h, b)| {
            h.contains("fde push-grant --delegated") || b.contains("fde push-grant --delegated")
        })
        .collect();
    assert!(
        !all.is_empty(),
        "a `##` section must name `fde push-grant --delegated` (the delegated run after report exit 0)"
    );
    // Prefer the one that also names deliver; several is fine, the first such.
    all.iter()
        .find(|(_, b)| b.contains("fde deliver"))
        .cloned()
        .unwrap_or_else(|| all[0].clone())
}

#[test]
fn the_old_final_confirmation_heading_is_gone() {
    let md = skill();
    let old = "最終確認 — 委任した target は、人間が「同意する」と答えるまで終わらない";
    assert!(
        !md.contains(old),
        "SKILL.md still carries the retired heading: {old}"
    );
    for (h, _) in sections(&md) {
        assert!(
            !(h.contains("最終確認") && h.contains("同意する")),
            "a section heading still waits for 同意する: {h}"
        );
    }
}

#[test]
fn after_report_exit_0_the_run_proceeds_to_merge_push_grant_and_deliver_without_asking() {
    let (h, b) = run_section(&skill());
    for want in [
        "fde report",
        "merge",
        "fde push-grant --delegated",
        "fde deliver",
    ] {
        assert!(
            b.contains(want) || h.contains(want),
            "section `{h}` names {want:?}"
        );
    }
    let alts = [
        "聞かず",
        "聞かない",
        "問わず",
        "確認せず",
        "確認なし",
        "待たず",
        "待たない",
        "without asking",
    ];
    assert!(
        has_any(&b, &alts),
        "section `{h}` must say the run proceeds without asking (one of {alts:?})"
    );
}

#[test]
fn an_exit_2_item_is_recorded_undetermined_and_never_auto_merged_or_auto_pushed() {
    let (h, b) = run_section(&skill());
    assert!(
        b.contains("undetermined"),
        "section `{h}` says undetermined"
    );
    assert!(
        b.contains("exit 2") || b.contains("判定不能"),
        "section `{h}` ties it to exit 2 / 判定不能"
    );
    let merge = [
        "自動で merge",
        "自動 merge",
        "merge しない",
        "merge せず",
        "merge を行わない",
        "auto-merge",
        "merge も",
    ];
    let push = [
        "自動で push",
        "自動 push",
        "push しない",
        "push せず",
        "push を行わない",
        "auto-push",
        "push も",
    ];
    assert!(
        has_any(&b, &merge),
        "section `{h}` must say the item is never merged ({merge:?})"
    );
    assert!(
        has_any(&b, &push),
        "section `{h}` must say the item is never pushed ({push:?})"
    );
}

#[test]
fn the_only_stops_that_remain_are_the_three_named_classes() {
    let (h, b) = run_section(&skill());
    for lit in [
        "ratify = \"human\"",
        "delete",
        "production",
        "payment",
        "external send",
        "customer submission",
    ] {
        assert!(
            b.contains(lit),
            "section `{h}` names the stop class string {lit:?}"
        );
    }
    assert!(
        b.contains("判断") || b.contains("spec-judgment") || b.contains("仕様の判断") || b.contains("blocking"),
        "section `{h}` names the first class: a spec-judgment Ask (blocking assumption / unresolvable contradiction)"
    );
    // Not a fourth stop: the retired ones must not be listed as stops here.
    for retired in [
        "最終確認: 待ち",
        "同意する と答える",
        "「同意する」と答える",
    ] {
        assert!(
            !b.contains(retired),
            "section `{h}` still lists a retired stop: {retired}"
        );
    }
}

#[test]
fn the_single_call_form_of_the_delegated_push_grant_is_documented() {
    let md = skill();
    let form = "fde push-grant --delegated --verdict";
    assert!(
        md.contains(form),
        "SKILL.md documents `{form} <FILE> <remote-url> <ref> <sha>`"
    );
    let line = md.lines().find(|l| l.contains(form)).unwrap();
    for ph in ["<remote-url>", "<ref>", "<sha>"] {
        assert!(
            md.lines().any(|l| l.contains(form) && l.contains(ph)) || line.contains(ph),
            "the form names the argument {ph} on its line: {line}"
        );
    }
}

#[test]
fn invariant_2_no_longer_says_merge_push_or_delivery_wait_for_the_human_consent() {
    let md = skill();
    let sec = md
        .find("## 不変条件")
        .expect("the invariants section exists");
    let start = sec + md[sec..].find("\n2. ").expect("invariant 2 exists") + 1;
    let rest = &md[start..];
    let end = rest.find("\n3. ").expect("invariant 3 follows");
    let inv2 = &rest[..end];
    assert!(
        !inv2.contains("同意する"),
        "invariant 2 must not wait for 同意する: {inv2}"
    );
    assert!(
        !inv2.contains("最終確認"),
        "invariant 2 must not point at a final confirmation: {inv2}"
    );
}
