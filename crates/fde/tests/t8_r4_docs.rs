// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t8 R4: the docs describe `fde run stall`. SKILL.md and README.ja.md carry `fde run stall`
//! and `idle_secs`, and `fde run stall` / `repeated_failure` / `idle` sit in the SAME paragraph
//! (blank-line separated). The /fde:loop skill has `fde run stall` and, in the same paragraph,
//! `小さく` (make the problem smaller, CLAUDE.md §0 W-G).
//! Run: `cargo test -p fde --test t8_r4_docs`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! These are phrase checks on paragraphs, which prove the words are present, not that the
//! prose is right.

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

const STALL: &str = "fde run stall";

fn has_stall_and_idle_secs(rel: &str) {
    let t = read(rel);
    assert!(t.contains(STALL), "{rel}: must mention `{STALL}`");
    assert!(t.contains("idle_secs"), "{rel}: must mention `idle_secs`");
}

fn same_paragraph(rel: &str) {
    let ps = paragraphs(&read(rel));
    assert!(
        ps.iter()
            .any(|p| p.contains(STALL) && p.contains("repeated_failure") && p.contains("idle")),
        "{rel}: `{STALL}`, `repeated_failure` and `idle` must share one paragraph"
    );
}

#[test]
fn skill_md_has_stall_and_idle_secs() {
    has_stall_and_idle_secs("skills/fde/SKILL.md");
}

#[test]
fn readme_ja_has_stall_and_idle_secs() {
    has_stall_and_idle_secs("README.ja.md");
}

#[test]
fn skill_md_stall_repeated_failure_idle_share_a_paragraph() {
    same_paragraph("skills/fde/SKILL.md");
}

#[test]
fn readme_ja_stall_repeated_failure_idle_share_a_paragraph() {
    same_paragraph("README.ja.md");
}

#[test]
fn loop_skill_has_stall_with_chiisaku_in_the_same_paragraph() {
    let rel = "skills/loop/SKILL.md";
    let t = read(rel);
    assert!(t.contains(STALL), "{rel}: must mention `{STALL}`");
    assert!(
        paragraphs(&t)
            .iter()
            .any(|p| p.contains(STALL) && p.contains("小さく")),
        "{rel}: `{STALL}` and `小さく` must share one paragraph"
    );
}
