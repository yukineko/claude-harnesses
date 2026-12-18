// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t11 R3: 表示と文書。`fde report` の要件一覧で smoke 要件に `smoke` と印を付け、
//! `[smoke] required = false` で外したときは `起動確認: 人間が外した (target.toml)` の行を出す。
//! README.ja.md・skills/fde/SKILL.md・skills/loop/SKILL.md に smoke 要件の書き方を書く。
//!
//! 実装者とは別の独立したテスト作者が書く。実装をこのテストに合わせる（緩めない）。
//!
//! Run: `cargo test -p fde --test t11_r3_display_docs`

mod change_support;
mod common;
mod deliver_support;
mod t11_completion_support;

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

use common::{code, show, stdout};
use t11_completion_support::*;

fn crate_file(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display())),
    )
}

fn lines_with<'a>(text: &'a str, id: &str) -> Vec<&'a str> {
    text.lines()
        .filter(|l| {
            l.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|w| w == id)
        })
        .collect()
}

// ---------------------------------------------------------------- report display

#[test]
fn report_marks_the_smoke_requirement_line() {
    let ch = target(&["R1", "R2"], Some("new"), &["R2"]);
    ch.done("R1", "a");
    ch.done("R2", "b");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "premise: complete target: {}", show(&r));
    let out = stdout(&r);
    let l2 = lines_with(&out, "R2");
    assert!(!l2.is_empty(), "premise: R2 appears in the report: {out}");
    assert!(
        l2.iter().any(|l| l.contains("smoke")),
        "a line naming the smoke requirement R2 carries `smoke`: {out}"
    );
}

#[test]
fn report_does_not_mark_the_normal_requirement_line_as_smoke() {
    let ch = target(&["R1", "R2"], Some("new"), &["R2"]);
    ch.done("R1", "a");
    ch.done("R2", "b");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "premise: complete target: {}", show(&r));
    let out = stdout(&r);
    let l1 = lines_with(&out, "R1");
    assert!(!l1.is_empty(), "premise: R1 appears in the report: {out}");
    assert!(
        l1.iter().all(|l| !l.contains("smoke")),
        "no line naming the normal R1 carries `smoke`: {out}"
    );
}

#[test]
fn report_says_the_human_turned_the_smoke_requirement_off() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nrequired = false\n");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "premise: report 0: {}", show(&r));
    assert!(
        both(&r).contains(HUMAN_OFF_LINE),
        "report carries the human-off line: {}",
        show(&r)
    );
}

#[test]
fn control_report_without_the_override_has_no_human_off_line() {
    let ch = target(&["R1"], Some("harness"), &[]);
    ch.done("R1", "a");
    let r = ch.report();
    assert!(
        !both(&r).contains(HUMAN_OFF_LINE),
        "no override, no human-off line: {}",
        show(&r)
    );
}

// ---------------------------------------------------------------- docs

const DOCS: [&str; 3] = [
    "README.ja.md",
    "skills/fde/SKILL.md",
    "skills/loop/SKILL.md",
];

#[test]
fn docs_name_the_smoke_kind() {
    for d in DOCS {
        let t = crate_file(d);
        assert!(
            t.contains("kind = \"smoke\""),
            "{d} mentions `kind = \"smoke\"`"
        );
    }
}

#[test]
fn docs_name_timeout_secs() {
    for d in DOCS {
        let t = crate_file(d);
        assert!(t.contains("timeout_secs"), "{d} mentions `timeout_secs`");
    }
}

#[test]
fn docs_name_the_smoke_required_switch() {
    for d in DOCS {
        let t = crate_file(d);
        assert!(
            t.contains("[smoke]") && t.contains("required"),
            "{d} documents `[smoke] required`"
        );
    }
}

#[test]
fn skill_docs_show_a_server_smoke_with_curl_in_one_paragraph() {
    for d in ["skills/fde/SKILL.md", "skills/loop/SKILL.md"] {
        let t = crate_file(d);
        let ok = t
            .split("\n\n")
            .any(|p| p.contains("smoke") && p.contains("curl"));
        assert!(ok, "{d}: one paragraph holds both `smoke` and `curl`");
    }
}
