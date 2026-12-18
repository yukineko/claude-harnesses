// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t15 R4: the docs say how to write `kind = "guard"`, that only a guard
//! completes with PASS, that a normal requirement needs RED->GREEN, and when
//! to use a guard. Run: `cargo test -p fde --test t15_r4_docs`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! These are phrase checks on paragraphs (blank-line separated), which prove
//! the words are present, not that the prose is right. A paragraph in a fenced
//! block counts as one paragraph per blank-line run, like any other text.

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display())),
    )
}

fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for l in text.lines() {
        if l.trim().is_empty() {
            if !cur.is_empty() {
                out.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(l);
        }
    }
    if !cur.is_empty() {
        out.push(cur.join("\n"));
    }
    out
}

const GUARD_KEY: &str = "kind = \"guard\"";
const DOCS: [&str; 2] = ["skills/fde/SKILL.md", "README.ja.md"];

#[test]
fn both_docs_contain_the_guard_key() {
    for d in DOCS {
        assert!(read(d).contains(GUARD_KEY), "{d} must contain {GUARD_KEY}");
    }
}

#[test]
fn guard_key_paragraph_says_pass_completes_and_normal_needs_red() {
    for d in DOCS {
        let ok = paragraphs(&read(d))
            .iter()
            .any(|p| p.contains(GUARD_KEY) && p.contains("PASS") && p.contains("RED"));
        assert!(
            ok,
            "{d}: one paragraph has {GUARD_KEY} together with PASS and RED"
        );
    }
}

#[test]
fn a_paragraph_says_when_to_use_a_guard_regression_vs_new_behaviour() {
    for d in DOCS {
        let ok = paragraphs(&read(d))
            .iter()
            .any(|p| p.contains("回帰") && p.contains("新しい"));
        assert!(ok, "{d}: one paragraph has both 回帰 and 新しい");
    }
}

#[test]
fn delegate_rs_comment_block_with_fully_red_then_green_mentions_guard() {
    let src = read("src/delegate.rs");
    let lines: Vec<&str> = src.lines().collect();
    let hits: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains("fully RED then GREEN"))
        .map(|(i, _)| i)
        .collect();
    assert!(
        !hits.is_empty(),
        "premise: delegate.rs has `fully RED then GREEN`"
    );
    let is_comment = |l: &str| l.trim_start().starts_with("//");
    for i in hits {
        let (mut a, mut b) = (i, i);
        while a > 0 && is_comment(lines[a - 1]) {
            a -= 1;
        }
        while b + 1 < lines.len() && is_comment(lines[b + 1]) {
            b += 1;
        }
        let block = lines[a..=b].join("\n");
        assert!(
            block.contains("guard"),
            "the comment block around line {} says `guard`: {block}",
            i + 1
        );
    }
}

#[test]
fn readme_paragraph_with_all_requirements_red_green_mentions_the_regression_guard() {
    let readme = read("README.ja.md");
    let ps: Vec<String> = paragraphs(&readme)
        .into_iter()
        .filter(|p| p.contains("全要件 RED→GREEN"))
        .collect();
    assert!(
        !ps.is_empty(),
        "premise: README.ja.md has a paragraph with 全要件 RED→GREEN"
    );
    for p in ps {
        assert!(
            p.contains("回帰ガード"),
            "every paragraph with 全要件 RED→GREEN says 回帰ガード: {p}"
        );
    }
}
