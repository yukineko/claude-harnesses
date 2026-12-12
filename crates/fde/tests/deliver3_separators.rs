// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-deliver3: the key-name rule no longer leaks through Unicode
//! blanks, a line break after the separator, or the assignment operators
//! `:=`, `::=`, `?=`, `+=`.
//! Run: `cargo test -p fde --test deliver3_separators`.
//!
//! Each command is recorded as RED then GREEN in a human-ratified fixture
//! (ledger written directly, A1: no `fde evidence` inside any CMD) and
//! `fde deliver` runs for real. Whole cells of traceability.csv are compared,
//! never substrings; test-spec.md is read as whole code spans (LF as one
//! space, TAB as `<U+0009>`); no `sekretvalue` word may remain in any of the
//! three documents (test-report.md carries no command text, observed on 0.1.96,
//! so the absence check covers all three).
//!
//! Fails today: every shape of the blank / line break / operator groups leaks.
//! Passes today: the negative controls and the controls.

mod common;
mod deliver2_support;
mod deliver3_support;
mod deliver_support;
use deliver2_support::*;
use deliver3_support::*;
use deliver_support::*;

#[test]
fn unicode_blanks_around_the_separator_are_skipped() {
    check_secrets(&[
        ("x --token　sekretvalue1", "x --token　[REDACTED]"),
        ("TOKEN　＝　sekretvalue2", "TOKEN　＝　[REDACTED]"),
        ("TOKEN　＝sekretvalue3", "TOKEN　＝[REDACTED]"),
        ("API_TOKEN：　sekretvalue4", "API_TOKEN：　[REDACTED]"),
        (
            "x --password\u{a0}sekretvalue5",
            "x --password\u{a0}[REDACTED]",
        ),
    ]);
}

#[test]
fn a_line_break_after_the_separator_is_skipped() {
    check_secrets(&[
        ("API_TOKEN：\nsekretvalue6", "API_TOKEN：\n[REDACTED]"),
        ("TOKEN=\nsekretvalue7", "TOKEN=\n[REDACTED]"),
        ("TOKEN＝\nsekretvalue8", "TOKEN＝\n[REDACTED]"),
        ("TOKEN:\nsekretvalue9", "TOKEN:\n[REDACTED]"),
    ]);
}

#[test]
fn assignment_operators_are_separators() {
    check_secrets(&[
        ("TOKEN := sekretvalue10", "TOKEN := [REDACTED]"),
        ("TOKEN::=sekretvalue11", "TOKEN::=[REDACTED]"),
        ("TOKEN ?= sekretvalue12", "TOKEN ?= [REDACTED]"),
        ("API_KEY += sekretvalue13", "API_KEY += [REDACTED]"),
    ]);
}

#[test]
fn negative_controls_are_not_changed() {
    // Names that are not secret names, and a separator with nothing after it.
    let same = [
        "author　＝　bob",
        "author := bob",
        "x --author　bob",
        "auth=1",
        "test_value ?= 1",
        "export TOKEN=",
    ];
    let pairs: Vec<(&str, &str)> = same.iter().map(|c| (*c, *c)).collect();
    check(&pairs, &[]);
}

#[test]
fn controls_that_pass_today_keep_passing() {
    check_secrets(&[
        ("TOKEN = sekretvalue14", "TOKEN = [REDACTED]"),
        ("TOKEN：sekretvalue15", "TOKEN：[REDACTED]"),
        ("x --token sekretvalue16", "x --token [REDACTED]"),
        ("API_KEY=sekretvalue17", "API_KEY=[REDACTED]"),
    ]);
}

#[test]
fn the_same_strings_in_a_statement_are_not_touched_by_form_two() {
    // A6 form 2 applies to test commands only (fde-deliver F7): a requirement
    // statement keeps `TOKEN := sekretvalue18` as written.
    let d = fixture("TOKEN := sekretvalue18", &["a"], &["echo x"]).deliver_docs();
    assert!(
        d.spec_md.contains("TOKEN := sekretvalue18"),
        "the statement must be written as it is; test-spec.md:\n{}",
        d.spec_md
    );
}

#[test]
fn the_redacted_record_count_counts_the_redacted_commands_only() {
    // New shapes (redacted) mixed with negative controls (kept): the line
    // `秘密の値を伏せ字にした記録` lists exactly the records of the redacted ones.
    let pairs: [(&str, &str); 6] = [
        ("TOKEN := sekretvalue10", "TOKEN := [REDACTED]"),
        ("x --token　sekretvalue1", "x --token　[REDACTED]"),
        ("TOKEN=\nsekretvalue7", "TOKEN=\n[REDACTED]"),
        ("author := bob", "author := bob"),
        ("auth=1", "auth=1"),
        ("export TOKEN=", "export TOKEN="),
    ];
    let d = check_secrets(&pairs);
    // ledger position of the i-th command: RED 2i+1, GREEN 2i+2.
    let mut want: Vec<usize> = Vec::new();
    for (i, (cmd, cell)) in pairs.iter().enumerate() {
        if cmd != cell {
            want.push(2 * i + 1);
            want.push(2 * i + 2);
        }
    }
    let sec = section(&d.report_md, "2.");
    let line = line_with(&sec, &["秘密の値を伏せ字にした記録"]);
    let mut got = ev_ids(&line);
    got.sort_unstable();
    assert_eq!(got, want, "EV ids of the redacted records: {line}");
    assert_eq!(
        first_int_on(&sec, &["秘密の値を伏せ字にした記録"]) as usize,
        want.len(),
        "the count equals the number of such records: {line}"
    );
}
