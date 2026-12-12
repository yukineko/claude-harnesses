// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-deliver4: (a) a word that looks like a long option after
//! `--<secret name>` is the value; (b) a scheme word directly followed by a line
//! break is redacted together with the line break and the value.
//! Run: `cargo test -p fde --test deliver4_values`.
//!
//! Ledger written directly (A1: no `fde evidence` inside any CMD; none is run by
//! the test). Whole cells of traceability.csv, whole code spans of test-spec.md,
//! and no `sekretvalue` word in any of the three documents.
//!
//! Fails today: the long-option-looking value group and the scheme-then-line-
//! break group. Passes today: the controls and negative controls.
//!
//! Base-commit constant (captured 2026-12-12 on the unchanged tree 28ed2b525,
//! fde 0.1.106): the cell of `authorization: bearer sekretvalue5` and of
//! `authorization: bearer<LF>  sekretvalue5` is `authorization: [REDACTED]` (F10).

mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;
use deliver4_support::*;

/// Captured at base commit 28ed2b525 on 2026-12-12 (redact-to-end rule of `authorization`).
const AUTH_BASE: &str = "authorization: [REDACTED]";

#[test]
fn a_long_option_looking_word_after_a_secret_flag_is_the_value() {
    check_secrets4(&[
        ("x --token --abc", "x --token [REDACTED]"),
        (
            "x --password --sekretvalue1 --verbose",
            "x --password [REDACTED] --verbose",
        ),
        ("x --api-key --abc=def y", "x --api-key [REDACTED] y"),
    ]);
}

#[test]
fn old_shape_controls_of_the_flag_rule_stay() {
    check4(
        &[
            ("x --password-stdin -u alice", "x --password-stdin -u alice"),
            ("x --token -", "x --token -"),
            ("x --token --", "x --token --"),
            ("x --token=abc", "x --token=[REDACTED]"),
        ],
        &[],
    );
}

#[test]
fn negative_controls_of_the_flag_rule_are_not_touched() {
    check4(
        &[
            ("x --verbose --abc", "x --verbose --abc"),
            ("x --name --abc", "x --name --abc"),
        ],
        &[],
    );
}

#[test]
fn a_flag_that_only_contains_a_secret_name_redacts_its_flag_looking_word() {
    // A2: `--tokenizer-off` contains `token`; the accepted failure direction.
    check4(
        &[("x --tokenizer-off --abc", "x --tokenizer-off [REDACTED]")],
        &[],
    );
}

#[test]
fn a_scheme_word_before_a_line_break_is_redacted_with_the_break_and_the_value() {
    check_secrets4(&[
        ("API_TOKEN: Bearer\nsekretvalue2", "API_TOKEN: [REDACTED]"),
        ("x --token=Bearer\nsekretvalue3", "x --token=[REDACTED]"),
        ("API_TOKEN: Basic\r\nsekretvalue4", "API_TOKEN: [REDACTED]"),
        ("authorization: bearer\n  sekretvalue5", AUTH_BASE),
    ]);
}

#[test]
fn old_shape_controls_of_the_scheme_rule_stay() {
    check_secrets4(&[
        ("API_TOKEN: Bearer sekretvalue6", "API_TOKEN: [REDACTED]"),
        ("API_TOKEN: Bearer", "API_TOKEN: [REDACTED]"),
    ]);
}

#[test]
fn a_scheme_word_before_a_line_break_after_a_name_that_is_not_secret_is_not_touched() {
    check4(&[("NOTE: Bearer\nv", "NOTE: Bearer\nv")], &[]);
}
