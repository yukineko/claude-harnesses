// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! env-confine R5: the blastguard freeze is recorded in blastguard-policy.md,
//! PLAN task 7 (CLAUDE.md must NOT carry it) (marked 進行中).
//!
//! Run: `cargo test -p fde --test envconfine_freeze_docs`.

use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"))
}

#[test]
fn blastguard_policy_has_freeze_section() {
    let d = read("docs/specs/blastguard-policy.md");
    assert!(d.contains("## 凍結（2026-12-12）"), "heading missing");
    assert!(d.contains("凍結して環境で縛る"), "ruling quote missing");
    assert!(d.contains("system-harm"), "word system-harm missing");
    assert!(d.contains("frozen"), "word frozen missing");
    assert!(d.contains("push-grant.md"), "link to push-grant.md missing");
    // The anchors must sit inside the new section, not elsewhere in the file.
    let start = d.find("## 凍結（2026-12-12）").expect("heading missing");
    let rest = &d[start..];
    let end = rest[3..].find("\n## ").map(|i| i + 3).unwrap_or(rest.len());
    let sec = &rest[..end];
    for a in [
        "凍結して環境で縛る",
        "system-harm",
        "frozen",
        "push-grant.md",
    ] {
        assert!(
            sec.contains(a),
            "anchor {a:?} not inside the freeze section"
        );
    }
}

#[test]
fn claude_md_has_no_freeze_line() {
    let d = read("CLAUDE.md");
    let lines: Vec<&str> = d
        .lines()
        .filter(|l| l.contains("凍結（2026-12-12）") || l.contains("blastguard-policy.md#"))
        .collect();
    assert!(
        lines.is_empty(),
        "CLAUDE.md must carry no freeze line (user answer: CLAUDE.md には書かない): {lines:?}"
    );
}

#[test]
fn plan_task7_row_in_progress_and_red_sentence_kept() {
    let d = read("docs/PLAN-harness-under-short-timelines.md");
    let rows: Vec<&str> = d
        .lines()
        .filter(|l| l.starts_with("| 7 |") && l.contains("不可逆な操作を環境で縛る"))
        .collect();
    assert_eq!(rows.len(), 1, "task 7 row not found exactly once");
    let r = rows[0];
    assert!(
        r.contains("進行中"),
        "task 7 row must be marked 進行中: {r}"
    );
    assert!(
        r.contains("人間の確認なしに不可逆な操作が実行できる"),
        "RED sentence must stay unchanged: {r}"
    );
    assert!(
        r.contains("push-grant.md"),
        "task 7 row must link docs/specs/push-grant.md: {r}"
    );
}
