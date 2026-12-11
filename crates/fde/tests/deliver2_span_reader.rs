// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-deliver2: unit test of the CommonMark code-span reader that
//! `deliver2_looks` reads the documents with (`deliver_support::md_code_spans`).
//! Run: `cargo test -p fde --test deliver2_span_reader`.
//!
//! This tests the TEST HELPER, not `fde`, so it passes today by design: it is
//! the premise that makes `deliver2_looks` meaningful (a reader that is wrong
//! about padding would make every R4 assertion wrong). It is the spec's own
//! list: `a`, ` a ` (stripped), all spaces (kept), one side (kept), a
//! backtick edge (stripped), and a run of a different length inside.

mod common;
mod deliver_support;
use deliver_support::md_code_spans;

fn one(s: &str) -> String {
    let v = md_code_spans(s);
    assert_eq!(v.len(), 1, "exactly one span in {s:?}: {v:?}");
    v[0].clone()
}

#[test]
fn plain_span_is_its_content() {
    assert_eq!(one("`a`"), "a");
}

#[test]
fn one_space_on_both_sides_is_stripped_once() {
    assert_eq!(one("` a `"), "a");
    assert_eq!(one("`  a  `"), " a ", "only one space per side");
}

#[test]
fn all_space_content_is_kept() {
    assert_eq!(one("`  `"), "  ");
    assert_eq!(one("` `"), " ");
}

#[test]
fn a_space_on_one_side_only_is_kept() {
    assert_eq!(one("` a`"), " a");
    assert_eq!(one("`a `"), "a ");
}

#[test]
fn backtick_content_is_read_through_a_longer_fence() {
    assert_eq!(one("`` `a ``"), "`a");
    assert_eq!(one("`` a` ``"), "a`");
    assert_eq!(one("``a`b``"), "a`b", "a shorter run inside does not close");
    assert_eq!(one("```a``b```"), "a``b");
    assert_eq!(one("````  ````"), "  ");
}

#[test]
fn text_around_spans_is_not_content_and_several_spans_are_all_read() {
    assert_eq!(
        md_code_spans("- 仕様 ID: `SPEC-1` and `` `x` `` end"),
        vec!["SPEC-1".to_string(), "`x`".to_string()]
    );
}

#[test]
fn an_unclosed_run_is_literal_and_opens_nothing() {
    assert!(md_code_spans("`a").is_empty());
    assert!(md_code_spans("``a`").is_empty());
    assert_eq!(md_code_spans("`a `` b`"), vec!["a `` b".to_string()]);
}

#[test]
fn a_table_cell_pipe_escape_is_read_as_a_pipe() {
    assert_eq!(one("| `a\\|b` | x |"), "a|b");
}
