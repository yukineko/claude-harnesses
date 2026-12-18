#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t10 R4（文書）の語の検査。README.ja.md と skills/fde/SKILL.md にプロファイルの説明があり、
//! A5 の状態が済になっていること。語の検査だけで、文の正しさは証明しない。
//! パスは CARGO_MANIFEST_DIR から辿る。
//!
//! 固定した細部: A5 の状態は、docs/ANALYSIS-goal-gap-20261214.md の表で「一部 | A5」の行が
//! 無くなり「済 | A5」の行がある、または docs/DESIGN-client-delivery.md の A5 の行に「済」がある、
//! のどちらか。
//!
//! Run: `cargo test -p fde --test t10_r4_docs`

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

fn read(rel_from_manifest: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel_from_manifest);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display())),
    )
}

fn assert_has(rel: &str, word: &str) {
    assert!(read(rel).contains(word), "{rel} must contain `{word}`");
}

const README: &str = "README.ja.md";
const SKILL: &str = "skills/fde/SKILL.md";

#[test]
fn readme_mentions_profiles_markers_and_m2() {
    for w in ["profiles", "package.json", ".m2"] {
        assert_has(README, w);
    }
}

#[test]
fn skill_mentions_profiles_markers_and_m2() {
    for w in ["profiles", "package.json", ".m2"] {
        assert_has(SKILL, w);
    }
}

#[test]
fn a5_is_marked_done() {
    let analysis = read("../../docs/ANALYSIS-goal-gap-20261214.md");
    let design = read("../../docs/DESIGN-client-delivery.md");
    let norm = |l: &str| l.split_whitespace().collect::<Vec<_>>().join(" ");
    let partial_row = analysis.lines().any(|l| norm(l).contains("一部 | A5"));
    let done_row = analysis.lines().any(|l| norm(l).starts_with("| 済 | A5"));
    let analysis_ok = !partial_row && done_row;
    let design_ok = design
        .lines()
        .any(|l| l.contains("**A5**") && l.contains('済'));
    assert!(
        analysis_ok || design_ok,
        "A5 must be 済: ANALYSIS partial_row={partial_row}, done_row={done_row}; DESIGN's A5 line has no 済"
    );
}
