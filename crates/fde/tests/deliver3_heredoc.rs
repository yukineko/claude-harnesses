// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-deliver3: a heredoc after a secret `--name` has its body
//! redacted (every body line up to the terminator becomes one `[REDACTED]`
//! line; the operator line and the terminator line are kept).
//! Run: `cargo test -p fde --test deliver3_heredoc`.
//!
//! Same fixture and whole-cell checks as deliver3_separators; the commands hold
//! LF (and one TAB); each is seeded into the ledger directly (A1: no
//! `fde evidence` inside a CMD). test-spec.md holds each expected string as a
//! whole code span (LF as one space, TAB as `<U+0009>`).
//!
//! Fails today: every heredoc body leaks. Passes today: the empty body, the
//! no-secret heredoc, `<<<`.

mod common;
mod deliver2_support;
mod deliver3_support;
mod deliver_support;
use deliver2_support::*;
use deliver3_support::*;
use deliver_support::*;

#[test]
fn a_bare_heredoc_body_is_redacted() {
    check_secrets(&[(
        "x --token <<EOF\nsekretvalue30\nEOF",
        "x --token <<EOF\n[REDACTED]\nEOF",
    )]);
}

#[test]
fn quoted_dash_and_spaced_delimiters() {
    check_secrets(&[
        (
            "x --token <<'EOF'\nsekretvalue31\nEOF",
            "x --token <<'EOF'\n[REDACTED]\nEOF",
        ),
        (
            "x --token <<\"END\"\nsekretvalue31b\nEND",
            "x --token <<\"END\"\n[REDACTED]\nEND",
        ),
        (
            "x --token <<-EOF\n\tsekretvalue32\n\tEOF",
            "x --token <<-EOF\n[REDACTED]\n\tEOF",
        ),
        (
            "x --token << EOF\nsekretvalue33\nEOF",
            "x --token << EOF\n[REDACTED]\nEOF",
        ),
    ]);
}

#[test]
fn several_body_lines_become_one() {
    check_secrets(&[(
        "x --token <<EOF\nsekretvalue34\nsekretvalue35\nEOF",
        "x --token <<EOF\n[REDACTED]\nEOF",
    )]);
}

#[test]
fn equals_and_colon_separators_before_the_heredoc() {
    check_secrets(&[
        (
            "x --token=<<EOF\nsekretvalue36\nEOF",
            "x --token=<<EOF\n[REDACTED]\nEOF",
        ),
        (
            "x --token: <<EOF\nsekretvalue37\nEOF",
            "x --token: <<EOF\n[REDACTED]\nEOF",
        ),
    ]);
}

#[test]
fn the_rest_of_the_operator_line_and_the_text_after_the_terminator_are_kept() {
    check_secrets(&[(
        "x --token <<EOF | tool\nsekretvalue38\nEOF\necho after",
        "x --token <<EOF | tool\n[REDACTED]\nEOF\necho after",
    )]);
}

#[test]
fn the_rest_of_the_operator_line_is_still_scanned_by_the_key_name_rule() {
    check_secrets(&[(
        "x --token <<EOF --password sekretvalue45\nsekretvalue46\nEOF",
        "x --token <<EOF --password [REDACTED]\n[REDACTED]\nEOF",
    )]);
}

#[test]
fn a_later_secret_in_the_same_command_is_still_redacted() {
    check_secrets(&[(
        "x --token <<EOF\nsekretvalue39\nEOF\ny --password sekretvalue40",
        "x --token <<EOF\n[REDACTED]\nEOF\ny --password [REDACTED]",
    )]);
}

#[test]
fn a_missing_terminator_runs_to_the_end_and_a_prefix_line_is_body() {
    check_secrets(&[
        (
            "x --token <<EOF\nsekretvalue41",
            "x --token <<EOF\n[REDACTED]",
        ),
        (
            "x --token <<EOF\nEOFX sekretvalue42\nEOF",
            "x --token <<EOF\n[REDACTED]\nEOF",
        ),
    ]);
}

#[test]
fn an_empty_body_is_not_changed() {
    check_secrets(&[("x --token <<EOF\nEOF", "x --token <<EOF\nEOF")]);
}

#[test]
fn controls() {
    check_secrets(&[
        ("cat <<EOF\nhello\nEOF", "cat <<EOF\nhello\nEOF"),
        ("x --token <<< sekretvalue43", "x --token [REDACTED]"),
        // An uncertain value is redacted to the end, as today.
        (
            "API_TOKEN=$(cat <<EOF\nsekretvalue44\nEOF\n)",
            "API_TOKEN=[REDACTED]",
        ),
    ]);
}

fn absent_after_deliver(cmd: &str, words: &[&str]) -> Docs {
    let d = fixture("s", &["a"], &[cmd]).deliver_docs();
    for w in words {
        assert_absent(&d, w);
    }
    d
}

#[test]
fn two_heredocs_on_one_line_both_bodies_are_redacted() {
    check(
        &[(
            "x --token <<A --password <<B\nsekretB1\nA\nsekretB2\nB",
            "x --token <<A --password [REDACTED]\n[REDACTED]\nA\n[REDACTED]\nB",
        )],
        &["sekretB1", "sekretB2"],
    );
}

#[test]
fn a_second_heredoc_after_a_pipe_has_its_body_redacted() {
    check(
        &[(
            "x --token <<EOF | y --secret <<EOF2\nsekretB22\nEOF\nsekretB23\nEOF2",
            "x --token <<EOF | y --secret <<EOF2\n[REDACTED]\nEOF\n[REDACTED]\nEOF2",
        )],
        &["sekretB22", "sekretB23"],
    );
}

#[test]
fn an_uncertain_value_on_the_operator_line_is_redacted_to_the_end() {
    // fde-deliver A6: an open quote makes the end uncertain, so everything to
    // the end of the command goes, including the lines that look like a body.
    absent_after_deliver(
        "x --token <<EOF --password \"sekretB19 two\nbody\nEOF\nmore sekretB20\"",
        &["sekretB19", "sekretB20"],
    );
}
