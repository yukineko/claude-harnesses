// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t16 R6: phrase checks on `skills/fde/SKILL.md` and `README.ja.md`.
//! Run: `cargo test -p fde --test t16_r6_docs`.
//!
//! Test-author assumptions: a paragraph is a run of lines separated by blank lines (a line that
//! is empty or only whitespace); "same paragraph" is plain substring containment within one
//! paragraph. Paths come from CARGO_MANIFEST_DIR. These are word checks only: they do not
//! prove the sentences are correct, only that the terms were written together.

use std::fs;
use std::path::PathBuf;

fn doc(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                out.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(line);
        }
    }
    if !cur.is_empty() {
        out.push(cur.join("\n"));
    }
    out
}

fn assert_contains(rel: &str, word: &str) {
    assert!(doc(rel).contains(word), "{rel} must contain `{word}`");
}

fn assert_same_paragraph(rel: &str, words: &[&str]) {
    let text = doc(rel);
    let ok = paragraphs(&text)
        .iter()
        .any(|p| words.iter().all(|w| p.contains(w)));
    assert!(
        ok,
        "{rel}: no single paragraph contains all of {words:?}"
    );
}

const SKILL: &str = "skills/fde/SKILL.md";
const README: &str = "README.ja.md";

#[test]
fn skill_has_fde_version() {
    assert_contains(SKILL, "fde --version");
}

#[test]
fn readme_has_fde_version() {
    assert_contains(README, "fde --version");
}

#[test]
fn skill_has_reload_plugins() {
    assert_contains(SKILL, "/reload-plugins");
}

#[test]
fn readme_has_reload_plugins() {
    assert_contains(README, "/reload-plugins");
}

#[test]
fn skill_tdd_task_and_green_same_paragraph() {
    assert_same_paragraph(SKILL, &["--tdd-task", "green"]);
}

#[test]
fn readme_tdd_task_and_green_same_paragraph() {
    assert_same_paragraph(README, &["--tdd-task", "green"]);
}

#[test]
fn skill_deliver_forget_worktree_same_paragraph() {
    assert_same_paragraph(SKILL, &["deliver", "forget", "worktree"]);
}

#[test]
fn readme_deliver_forget_worktree_same_paragraph() {
    assert_same_paragraph(README, &["deliver", "forget", "worktree"]);
}

#[test]
fn skill_enterworktree_and_cd_same_paragraph() {
    assert_same_paragraph(SKILL, &["EnterWorktree", "cd"]);
}

#[test]
fn readme_enterworktree_and_cd_same_paragraph() {
    assert_same_paragraph(README, &["EnterWorktree", "cd"]);
}
