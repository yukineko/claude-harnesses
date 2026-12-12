// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-deliver4: three more spellings of the prefix of a home path
//! are redacted to `~`: (a) a dot segment written `%2e` / `%2E`, (b) a separator
//! double-encoded `%252F` / `%252f` (only two levels are decoded, A4), (c) a
//! `..` segment before the prefix (A5).
//! Run: `cargo test -p fde --test deliver4_prefix`.
//!
//! Ledger written directly (A1); whole cells of traceability.csv and whole code
//! spans of test-spec.md; the word `alice` must not survive where the group
//! redacts it.
//!
//! Fails today: the three spelling groups. Passes today (to be reported): the
//! negative controls and the old-shape controls.

mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;
use deliver4_support::*;

#[test]
fn a_dot_segment_written_percent_2e_is_skipped() {
    check4(
        &[
            ("ls /%2e/Users/alice", "ls ~"),
            ("ls /%2E/home/alice/x", "ls ~/x"),
            ("ls /Users/%2e/alice", "ls ~"),
            ("ls %2F%2e%2FUsers%2Falice", "ls ~"),
        ],
        &["alice"],
    );
}

#[test]
fn a_double_encoded_separator_is_decoded() {
    check4(
        &[
            ("ls %252FUsers%252Falice", "ls ~"),
            ("ls %252fhome%252falice/x", "ls ~/x"),
            ("ls /Users%252Falice", "ls ~"),
        ],
        &[],
    );
}

#[test]
fn a_triple_encoded_separator_is_not_decoded() {
    let c = "ls %25252FUsers%25252Falice";
    check4(&[(c, c)], &[]);
}

#[test]
fn a_dot_dot_segment_before_the_prefix_is_skipped() {
    check4(
        &[
            ("ls /../Users/alice", "ls ~"),
            ("ls /../../home/alice/x", "ls ~/x"),
            ("ls /./../Users/alice", "ls ~"),
        ],
        &["alice"],
    );
}

#[test]
fn a_relative_or_trailing_dot_dot_is_not_a_prefix_spelling() {
    check4(
        &[
            ("ls src/../Users/alice", "ls src/../Users/alice"),
            ("ls /Users/../etc", "ls /Users/../etc"),
        ],
        &[],
    );
}

#[test]
fn negative_controls_are_not_changed() {
    check4(
        &[
            ("ls /%2e/etc", "ls /%2e/etc"),
            ("ls %252Fetc", "ls %252Fetc"),
            ("ls /../etc/passwd", "ls /../etc/passwd"),
            ("ls /api%252Fusers%252Fme", "ls /api%252Fusers%252Fme"),
        ],
        &[],
    );
}

#[test]
fn old_shape_controls_stay() {
    check4(
        &[
            ("ls /./Users/alice", "ls ~"),
            ("ls %2FUsers%2Falice", "ls ~"),
        ],
        &["alice"],
    );
}
