// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t9 R4: the docs describe what R1-R3 built.
//!
//! - hypothesis README (the Japanese one, which exists): `hypothesis measure`
//!   and `metric=value`.
//! - fde README.ja.md and skills/loop/SKILL.md: `await-measurement` and
//!   `compass outcome` (the intake done write-back).
//! - docs/DESIGN-fde-stage4-sources.md: pieces 2, 4 and 5 are `済` in the status
//!   column of the piece table.
//!
//! NOT proven here: that the prose is correct or complete (e.g. exit-code table,
//! the metric-with-spaces caveat) - only that the named terms and states exist.

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    // crates/hypothesis -> repo root
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let p = repo_root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn assert_has(rel: &str, needles: &[&str]) {
    let text = read(rel);
    for n in needles {
        assert!(text.contains(n), "{rel} must mention `{n}`");
    }
}

#[test]
fn hypothesis_readme_documents_measure() {
    assert_has(
        "crates/hypothesis/README.ja.md",
        &["hypothesis measure", "metric=value"],
    );
}

#[test]
fn fde_readme_documents_intake_done_writeback() {
    assert_has(
        "crates/fde/README.ja.md",
        &["await-measurement", "compass outcome"],
    );
}

#[test]
fn loop_skill_documents_intake_done_writeback() {
    assert_has(
        "crates/fde/skills/loop/SKILL.md",
        &["await-measurement", "compass outcome"],
    );
}

fn piece_status(text: &str, n: u32) -> String {
    let after = text
        .split("## piece")
        .nth(1)
        .expect("the `## piece` section exists");
    let key = format!("| {n} |");
    let row = after
        .lines()
        .find(|l| l.trim_start().starts_with(&key))
        .unwrap_or_else(|| panic!("piece {n} row not found"));
    // columns: # | 内容 | 依存 | 規模 | 状態 | RED テスト | 証明しないこと
    let cols: Vec<&str> = row.split('|').collect();
    cols.get(5)
        .unwrap_or_else(|| panic!("piece {n} row has no status column: {row}"))
        .trim()
        .to_owned()
}

#[test]
fn design_doc_marks_pieces_2_4_5_done() {
    let text = read("docs/DESIGN-fde-stage4-sources.md");
    for n in [2u32, 4, 5] {
        assert_eq!(
            piece_status(&text, n),
            "済",
            "piece {n} status column must be 済"
        );
    }
}
