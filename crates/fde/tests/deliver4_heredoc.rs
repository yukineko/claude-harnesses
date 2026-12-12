// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-deliver4: two heredoc leaks of the key-name rule are closed.
//! (a) CRLF: a CR belongs to the delimiter word only when the word ends
//! directly at the CR of a CR LF line break of the operator line; every other
//! case matches the terminator exactly. (b) Order: every heredoc operator of a
//! command line is tracked in order; the secret body is hidden under every
//! reading (bash order, secret first, uncertain operators read both ways).
//! (c) Certainty (A14): an uncertain non-secret `<<` is read both ways.
//! Run: `cargo test -p fde --test deliver4_heredoc`.
//!
//! Ledger written directly (A1). Commands hold LF and CR LF bytes (written
//! with `\n` and `\r\n` below); the code span of test-spec.md shows CR LF and
//! LF as one space and a lone CR as `<U+000D>` (tests/deliver4_support `span4`).
//!
//! Fails today: every group that leaks or mis-places a body. Passes today (to be
//! reported): the old-shape controls, the negative controls, `<<<`.

mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;
use deliver4_support::*;

#[test]
fn a_crlf_heredoc_body_is_redacted_up_to_its_cr_terminator() {
    check_secrets4(&[
        (
            "x --token <<EOF\r\nsekretvalue1\r\nEOF\r\necho done",
            "x --token <<EOF\r\n[REDACTED]\r\nEOF\r\necho done",
        ),
        (
            "TOKEN=<<EOF\r\nsekretvalue2\r\nEOF",
            "TOKEN=<<EOF\r\n[REDACTED]\r\nEOF",
        ),
    ]);
}

#[test]
fn mixed_line_endings_never_close_the_body() {
    // LF operator line, CR LF terminator line: no terminator matched; the body
    // runs to the end of the text.
    check_secrets4(&[(
        "x --token <<EOF\nsekretvalue3\r\nEOF\r\necho done",
        "x --token <<EOF\n[REDACTED]",
    )]);
}

#[test]
fn a_delimiter_that_does_not_end_at_the_cr_does_not_match_a_cr_terminator() {
    check_secrets4(&[(
        "x --token <<EOF ; echo a\r\nsekretvalue8\r\nEOF\r\nmore",
        "x --token <<EOF ; echo a\r\n[REDACTED]",
    )]);
}

#[test]
fn old_shape_lf_heredoc_control_stays() {
    check_secrets4(&[(
        "x --token <<EOF\nsekretvalue4\nEOF\necho done",
        "x --token <<EOF\n[REDACTED]\nEOF\necho done",
    )]);
}

#[test]
fn an_earlier_heredoc_consumes_a_line_equal_to_a_later_terminator() {
    check_secrets4(&[(
        "cat <<A; y --token <<B\nB\nA\nsekretvalue5\nB",
        "cat <<A; y --token <<B\nB\nA\n[REDACTED]\nB",
    )]);
}

#[test]
fn ambiguous_order_hides_the_union_of_the_readings() {
    check_secrets4(&[
        (
            "cat <<A; y --token <<B\nsekretvalue6\nB\nA\nz",
            "cat <<A; y --token <<B\n[REDACTED]\nB\nA\n[REDACTED]",
        ),
        (
            "cat <<A; y --token <<B\nx\nA\nsekretvalue9\nB",
            "cat <<A; y --token <<B\n[REDACTED]\nB",
        ),
    ]);
}

#[test]
fn agreeing_readings_keep_the_single_body_of_bash() {
    check_secrets4(&[(
        "y --token <<B; cat <<A\nA\nB\nq\nA",
        "y --token <<B; cat <<A\n[REDACTED]\nB\nq\nA",
    )]);
}

#[test]
fn heredocs_without_a_secret_name_and_earlier_line_heredocs_are_unchanged_or_old_shape() {
    check_secrets4(&[
        (
            "cat <<A; cat <<B\nx\nA\ny\nB",
            "cat <<A; cat <<B\nx\nA\ny\nB",
        ),
        (
            "cat <<A\nB\nA\ny --token <<B\nsekretvalue7\nB",
            "cat <<A\nB\nA\ny --token <<B\n[REDACTED]\nB",
        ),
    ]);
}

#[test]
fn a_quoted_less_less_is_read_both_ways_and_the_union_is_hidden() {
    check_secrets4(&[(
        "echo \"<<C\"; y --token <<B\nsekretvalue10\nC\nB",
        "echo \"<<C\"; y --token <<B\n[REDACTED]\nB",
    )]);
}

#[test]
fn an_arithmetic_shift_is_read_both_ways_and_no_line_c_is_shown() {
    check_secrets4(&[(
        "echo $((1<<C)); y --token <<B\nsekretvalue11\nC\nB",
        "echo $((1<<C)); y --token <<B\n[REDACTED]\nB",
    )]);
}

/// Spec R4(c) says the cell of `y --token <<<sekretvalue12` equals
/// `y --token <<<[REDACTED]` "as today". Observed at base 28ed2b525 on
/// 2026-12-12 it is `y --token [REDACTED]` (the `<<<` operator is read as a
/// separator and removed); the spec premise is false on the base. This control
/// pins the OBSERVED base cell, so it holds before and after; the spec text
/// disagrees with the observation and is reported to the caller.
#[test]
fn a_here_string_control_stays() {
    check_secrets4(&[("y --token <<<sekretvalue12", "y --token [REDACTED]")]);
}
