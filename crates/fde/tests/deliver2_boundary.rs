// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-deliver2: the `sk-` secret format gets a left boundary.
//! Run: `cargo test -p fde --test deliver2_boundary`.
//!
//! Commands are recorded as RED then GREEN in a human-ratified fixture and
//! `fde deliver` runs for real. Cells of traceability.csv are compared whole,
//! never as substrings; the Markdown documents are read as whole code spans
//! with the CommonMark reader of `deliver_support`.
//!
//! Fails today: `disk-usage-report-for-hosts`, `task-list-of-things-and-more-stuff`
//! and `xsk-` + 22 letters are redacted (observed by the spec author on the
//! installed 0.1.96). Passes today (controls): the redacted shapes and AKIA,
//! ghp_, github_pat_.
//!
//! Reading of the spec: the acceptance says the 22-letter string appears in
//! none of the three documents, yet the same list pins the KEPT cell
//! `echo xsk-abcdefghijklmnopqrstuv`, which contains it. The two cannot both
//! hold literally; the test removes the kept `xsk-` spelling first and then
//! requires the string to be absent (so every other place that would leak it
//! is still caught).

mod common;
mod deliver2_support;
mod deliver_support;
use deliver2_support::*;
use deliver_support::*;

const L22: &str = "abcdefghijklmnopqrstuv";

const KEPT: [&str; 3] = [
    "echo disk-usage-report-for-hosts",
    "echo task-list-of-things-and-more-stuff",
    "echo xsk-abcdefghijklmnopqrstuv",
];

const REDACTED: [(&str, &str); 3] = [
    ("echo sk-abcdefghijklmnopqrstuv", "echo [REDACTED]"),
    ("KEY=sk-abcdefghijklmnopqrstuv", "KEY=[REDACTED]"),
    ("x-sk-abcdefghijklmnopqrstuv", "x-[REDACTED]"),
];

/// Controls: other formats of A6 form 1 are not changed.
const OTHER_FORMATS: [(&str, &str); 3] = [
    ("echo AKIAABCDEFGHIJKLMNOP", "echo [REDACTED]"),
    (
        "echo ghp_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8",
        "echo [REDACTED]",
    ),
    (
        "echo github_pat_abcdefghijklmnopqrstuvwx",
        "echo [REDACTED]",
    ),
];

fn all_pairs() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = KEPT.iter().map(|c| (*c, *c)).collect();
    v.extend(REDACTED);
    v.extend(OTHER_FORMATS);
    v
}

#[test]
fn premise_the_letters_run_is_22_long() {
    assert_eq!(L22.len(), 22);
    assert!(REDACTED
        .iter()
        .all(|(c, _)| c.ends_with(&format!("sk-{L22}"))));
    assert!(KEPT[2].ends_with(&format!("xsk-{L22}")));
    assert_eq!(
        "usage-report-for-hosts".len(),
        22,
        "disk- case: 22 after sk-"
    );
    assert!(
        "list-of-things-and-more-stuff".len() >= 20,
        "task- case: 20+ after sk-"
    );
}

#[test]
fn a_sk_run_inside_a_word_is_kept_whole_in_csv_and_in_both_documents() {
    let d = check_pairs(&KEPT.iter().map(|c| (*c, *c)).collect::<Vec<_>>());
    // premise of the cells: each kept command appears (RED and GREEN rows).
    let n = cells(&d)
        .iter()
        .filter(|c| KEPT.contains(&c.as_str()))
        .count();
    assert_eq!(n, KEPT.len() * 2, "one RED row and one GREEN row each");
}

#[test]
fn a_sk_run_after_a_non_alphanumeric_is_redacted_and_only_that_part() {
    check_pairs(&REDACTED);
}

#[test]
fn the_letters_of_a_redacted_secret_are_in_none_of_the_three_documents() {
    let d = check_pairs(&all_pairs());
    for (name, text) in d.all() {
        let rest = text.replace("xsk-abcdefghijklmnopqrstuv", "");
        assert!(
            !rest.contains(L22),
            "{name} leaks the secret letters outside the kept `xsk-` spelling"
        );
    }
}

#[test]
fn a_statement_and_an_acceptance_item_with_the_same_two_shapes_behave_the_same() {
    let raw = "keep disk-usage-report-for-hosts and drop sk-abcdefghijklmnopqrstuv now";
    let want = "keep disk-usage-report-for-hosts and drop [REDACTED] now";
    let fx = fixture(raw, &[raw], &["echo x"]);
    let d = fx.deliver_docs();
    let spans = md_code_spans(&d.spec_md);
    let n = spans.iter().filter(|s| *s == want).count();
    assert!(
        n >= 2,
        "statement and acceptance are both whole spans equal to {want:?} (found {n}); spans: {spans:?}"
    );
    assert!(
        spans.iter().all(|s| s != raw),
        "the raw sentence is not a span"
    );
    assert!(
        !d.spec_md
            .replace("disk-usage-report-for-hosts", "")
            .contains(L22),
        "no secret letters in test-spec.md"
    );
}

#[test]
fn the_redacted_record_count_counts_the_redacted_commands_only() {
    let pairs = all_pairs();
    let d = check_pairs(&pairs);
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
    assert_eq!(
        got, want,
        "EV ids of the records of the redacted commands: {line}"
    );
    assert_eq!(
        first_int_on(&sec, &["秘密の値を伏せ字にした記録"]) as usize,
        want.len(),
        "the count equals the number of such records: {line}"
    );
}

/// A key glued after another redacted key must not leak: the left boundary of
/// `sk-` is judged on the text as redacted so far, not on the original bytes.
#[test]
fn a_sk_key_glued_after_another_redacted_key_is_redacted_too() {
    let cmd = "echo AKIAIOSFODNN7EXAMPLEsk-abcdefghijklmnopqrstuB3";
    let fx = fixture("s", &["a"], &[cmd]);
    let d = fx.deliver_docs();
    assert!(
        cells(&d)
            .iter()
            .all(|c| !c.contains("abcdefghijklmnopqrstu")),
        "the second key leaks in a cell: {:?}",
        cells(&d)
    );
    assert_absent(&d, "abcdefghijklmnopqrstu");
}

#[test]
fn control_other_secret_formats_are_redacted_as_before() {
    check_pairs(&OTHER_FORMATS);
}
