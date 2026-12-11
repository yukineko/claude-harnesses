// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-deliver2: the key-name rule of A6 form 2 (test commands
//! only) redacts four more shapes that leak today.
//! Run: `cargo test -p fde --test deliver2_secret_shapes`.
//!
//! Each command is recorded as RED and GREEN in a human-ratified fixture and
//! `fde deliver` runs for real. The WHOLE command cell of traceability.csv is
//! compared with the expected string (never a substring), and the same string
//! must be a whole code span of test-spec.md (read with the CommonMark reader
//! of `deliver_support`). The secret is a distinct word `sekretvalueN`.
//!
//! Fails today (the spec author observed each leak on the installed 0.1.96):
//! `<<<` after the key name or `--name=`, scheme words after any key name,
//! blanks around `=`, and the full-width `＝` / `：`.
//! Passes today: the three controls, the not-touched names and the
//! apostrophe-in-a-comment command (the spec's A2: not reproducible, so a
//! control and no requirement).
//!
//! Readings of the spec:
//! - `Token` and `Digest` as scheme words, and `Basic`/`bearer` in other case,
//!   are in the statement but not in its pinned cell list; the extra test
//!   `scheme_words_token_and_digest_in_any_case` follows the statement and
//!   expects the same shape of cell as the pinned `Bearer`/`Basic` ones.
//! - test-report.md carries no command text (observed), so the "same spans"
//!   claim is checked on test-spec.md, and "no `sekretvalue` word" on all three.

mod common;
mod deliver2_support;
mod deliver_support;
use deliver2_support::*;
use deliver_support::*;

const HERE_STRING: [(&str, &str); 2] = [
    ("tool --token <<< sekretvalue1", "tool --token [REDACTED]"),
    ("tool --token=<<< sekretvalue2", "tool --token=[REDACTED]"),
];

const SCHEME: [(&str, &str); 3] = [
    (
        "echo hi; API_TOKEN: Bearer sekretvalue3",
        "echo hi; API_TOKEN: [REDACTED]",
    ),
    ("API_TOKEN: bearer sekretvalue4", "API_TOKEN: [REDACTED]"),
    ("API_TOKEN: Basic sekretvalue5", "API_TOKEN: [REDACTED]"),
];

const BLANKS: [(&str, &str); 3] = [
    ("SECRET_KEY = sekretvalue6", "SECRET_KEY = [REDACTED]"),
    (
        "export SECRET_KEY = sekretvalue7",
        "export SECRET_KEY = [REDACTED]",
    ),
    ("password = sekretvalue8", "password = [REDACTED]"),
];

const FULL_WIDTH: [(&str, &str); 3] = [
    ("TOKEN＝sekretvalue9", "TOKEN＝[REDACTED]"),
    (
        "x --password ＝ sekretvalue10",
        "x --password ＝ [REDACTED]",
    ),
    ("TOKEN：sekretvalue11", "TOKEN：[REDACTED]"),
];

const NOT_TOUCHED: [&str; 3] = ["author = bob", "auth=1", "test_value = 1"];

const CONTROLS: [(&str, &str); 3] = [
    ("x --token sekretvalue12", "x --token [REDACTED]"),
    ("API_KEY=sekretvalue13", "API_KEY=[REDACTED]"),
    (
        "x Authorization: Bearer sekretvalue14",
        "x Authorization: [REDACTED]",
    ),
];

#[test]
fn a_here_string_operator_is_skipped_and_the_word_after_it_is_the_value() {
    check_pairs(&HERE_STRING);
}

#[test]
fn an_auth_scheme_word_after_any_secret_key_name_is_skipped() {
    check_pairs(&SCHEME);
}

#[test]
fn blanks_around_the_separator_do_not_hide_the_value() {
    check_pairs(&BLANKS);
}

#[test]
fn full_width_separators_do_not_hide_the_value() {
    check_pairs(&FULL_WIDTH);
}

#[test]
fn scheme_words_token_and_digest_in_any_case() {
    check_pairs(&[
        ("API_TOKEN: Token sekretvalue18", "API_TOKEN: [REDACTED]"),
        ("API_TOKEN: DIGEST sekretvalue19", "API_TOKEN: [REDACTED]"),
        ("API_TOKEN: BASIC sekretvalue20", "API_TOKEN: [REDACTED]"),
    ]);
}

#[test]
fn no_sekretvalue_word_is_in_any_of_the_three_documents() {
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    pairs.extend(HERE_STRING);
    pairs.extend(SCHEME);
    pairs.extend(BLANKS);
    pairs.extend(FULL_WIDTH);
    pairs.extend(CONTROLS);
    let d = check_pairs(&pairs);
    assert_absent(&d, "sekretvalue");
}

#[test]
fn a_secret_shape_in_a_requirement_statement_is_not_redacted_by_the_key_name_rule() {
    // Form 2 is for test commands only (fde-deliver A6); a sentence keeps it.
    // Passes today and must keep passing: the widened rule must not leak into text.
    let s = "set SECRET_KEY = abc and TOKEN＝abc and API_TOKEN: Bearer abc to test";
    let fx = fixture(s, &[s], &["echo x"]);
    let d = fx.deliver_docs();
    let n = md_code_spans(&d.spec_md).iter().filter(|x| *x == s).count();
    assert!(n >= 2, "statement and acceptance stay verbatim spans: {n}");
}

#[test]
fn names_that_are_not_secret_names_are_not_touched_with_or_without_blanks() {
    let pairs: Vec<(&str, &str)> = NOT_TOUCHED.iter().map(|c| (*c, *c)).collect();
    check_pairs(&pairs);
}

#[test]
fn control_the_forms_that_already_work_still_work() {
    check_pairs(&CONTROLS);
}

#[test]
fn control_an_apostrophe_in_a_shell_comment_before_the_secret_still_redacts_it() {
    let cmd = "# don't\nx --token \"sekretvalue15 two\"";
    let fx = fixture("s", &["a"], &[cmd]);
    let d = fx.deliver_docs();
    assert_absent(&d, "sekretvalue15");
    assert!(
        cells(&d).iter().all(|c| c != cmd),
        "the raw command is not a cell"
    );
}
