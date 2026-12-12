// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of the amended spec fde-deliver4 (A15): a long-option-looking word after
//! `--<secret name>` is that flag's value; if that word itself contains a secret
//! name the scan also continues from it, at every word it reaches. The `-`, `--`
//! and `-stdin` exceptions take precedence. Run:
//! `cargo test -p fde --test deliver4b_values`.
//!
//! New acceptance items only (tests/deliver4_values.rs keeps the earlier ones).
//! Ledger written directly (A1: no `fde evidence`); whole cells of
//! traceability.csv, whole code spans of test-spec.md, and the secret word in no
//! document.
//!
//! Fails today: the secret-named value word and the continue-rule groups.
//! Passes today (to be reported): the exceptions-take-precedence group, if the
//! base already behaves so.

mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;
use deliver4_support::*;

#[test]
fn a_secret_named_long_option_after_a_secret_flag_is_its_value() {
    check4(
        &[
            ("x --password --secret", "x --password [REDACTED]"),
            ("x --token --api-key k1", "x --token [REDACTED] [REDACTED]"),
        ],
        &["k1"],
    );
}

#[test]
fn a_valueless_secret_named_flag_swallows_the_next_flag_and_the_secret_is_still_hidden() {
    // Re-anchors tests/deliver_unsafe_text.rs:776 (A15): `--password` is the
    // value of `--no-token-cache`, and `S3crA` is still hidden.
    check4(
        &[(
            "login --no-token-cache --password S3crA",
            "login --no-token-cache [REDACTED] [REDACTED]",
        )],
        &["S3crA"],
    );
}

#[test]
fn the_continue_rule_applies_again_at_every_word_it_reaches() {
    check_secrets4(&[(
        "x --a-token --b-token --c-token sekretvalue6",
        "x --a-token [REDACTED] [REDACTED] [REDACTED]",
    )]);
}

#[test]
fn a_secret_named_word_with_an_equals_sign_is_read_as_name_value() {
    // The name part of `--password=abc` is `--password`; the next word is not its value.
    check4(
        &[("x --token --password=abc y", "x --token [REDACTED] y")],
        &["abc"],
    );
}

#[test]
fn the_stdin_exception_takes_precedence_over_the_continue_rule() {
    check4(
        &[("x --token --password-stdin foo", "x --token [REDACTED] foo")],
        &[],
    );
}

#[test]
fn a_stdin_flag_keeps_the_next_flag_readable_and_the_secret_after_it_is_hidden() {
    // As tests/deliver_unsafe_text.rs:781 expects: `--token` readable, `S3crB` hidden.
    check4(
        &[(
            "docker login --password-stdin --token S3crB",
            "docker login --password-stdin --token [REDACTED]",
        )],
        &["S3crB"],
    );
}
