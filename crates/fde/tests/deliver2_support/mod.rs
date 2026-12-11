// Shared fixture for the fde-deliver2 tests (R1 boundary, R2 secret shapes, R3 home paths).
// Integration-test helper: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! A test file declares `mod common; mod deliver_support; mod deliver2_support;`.
//! The ledger is written directly (`fde evidence` is never called); every
//! command gets a RED and then a GREEN record, so ledger positions are
//! `2i+1` (RED) and `2i+2` (GREEN) for the i-th command (0-based), and the EV
//! id of a record is its 1-based position.

use crate::deliver_support::*;

/// Human-ratified target with one requirement R1; every command gets a RED
/// and a clean GREEN. The installed `fde report` must accept the ledger.
pub fn fixture(statement: &str, acceptance: &[&str], cmds: &[&str]) -> Fx {
    let fx = Fx::human(&spec_text(&[("R1", statement, acceptance)]));
    let mut v = Vec::new();
    for c in cmds {
        v.push(red("R1", c));
        v.push(green("R1", c));
    }
    fx.append(&v);
    fx.assert_report(0, "premise: the ledger is accepted by the installed report");
    fx
}

/// The command cells (column 2) of traceability.csv, header dropped.
pub fn cells(d: &Docs) -> Vec<String> {
    d.rows()[1..].iter().map(|r| r[1].clone()).collect()
}

/// Whole-cell check: some row has the cell `want`, and, when the command was
/// changed, no row keeps the raw command as its cell.
pub fn assert_cell(d: &Docs, cmd: &str, want: &str) {
    let cs = cells(d);
    assert!(
        cs.iter().any(|c| c == want),
        "the cell of {cmd:?} must equal {want:?}; cells: {cs:?}"
    );
    if cmd != want {
        assert!(
            cs.iter().all(|c| c != cmd),
            "the raw command {cmd:?} must not be a cell; cells: {cs:?}"
        );
    }
}

/// `want` is a whole code span (read with the CommonMark reader) in
/// test-spec.md; when `cmd != want` the raw command is not a whole span in it.
/// Reading of the spec: the acceptance says "test-spec.md and test-report.md",
/// but test-report.md carries no command at all (only EV ids; observed on
/// 0.1.96), so the span check is made on the document that carries them and
/// test-report.md is covered by `assert_absent`.
pub fn assert_spans(d: &Docs, cmd: &str, want: &str) {
    let spans = md_code_spans(&d.spec_md);
    assert!(
        spans.iter().any(|s| s == want),
        "test-spec.md: {cmd:?} must be a whole span equal to {want:?}; spans: {spans:?}"
    );
    if cmd != want {
        assert!(
            spans.iter().all(|s| s != cmd),
            "test-spec.md: the raw command {cmd:?} must not be a span; spans: {spans:?}"
        );
    }
}

/// Run the pinned (command, expected cell) pairs through `fde deliver` and
/// check the cells and the spans in both Markdown documents. Returns the docs.
pub fn check_pairs(pairs: &[(&str, &str)]) -> Docs {
    let cmds: Vec<&str> = pairs.iter().map(|(c, _)| *c).collect();
    let fx = fixture("s", &["a"], &cmds);
    let d = fx.deliver_docs();
    for (cmd, want) in pairs {
        assert_cell(&d, cmd, want);
        assert_spans(&d, cmd, want);
    }
    d
}

/// A word that must appear in none of the three documents.
pub fn assert_absent(d: &Docs, word: &str) {
    for (name, text) in d.all() {
        assert!(!text.contains(word), "{name} still contains {word:?}");
    }
}
