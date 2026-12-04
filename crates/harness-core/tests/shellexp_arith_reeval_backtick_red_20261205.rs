#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (user ruling 2026-12-05, verifier R6-3): the single-quote exemption
//! does not cover arithmetic re-evaluation. bash's arithmetic evaluates an
//! array subscript inside a string operand again, so a backtick inside single
//! quotes in `[[ … -eq … ]]`, `let`, `(( ))` or `declare -i` may run. Such a
//! backtick is Forbidden, like eval re-entry.
//!
//! DOES NOT PROVE: that bash actually executes the backtick form (only the
//! `$(` form is known); zsh behaviour.
use harness_core::shellexp::{scan_command, Scan};

fn assert_forbidden(cmd: &str) {
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Forbidden(_)),
        "expected Forbidden for {cmd:?}, got {s:?}"
    );
}

fn assert_clean(cmd: &str) {
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Clean),
        "expected Clean for {cmd:?}, got {s:?}"
    );
}

#[test]
fn dbracket_arith_compare_single_quoted_backtick_subscript_is_forbidden() {
    assert_forbidden("[[ 'a[`touch PWN_a`]' -eq 0 ]]");
}

#[test]
fn let_single_quoted_backtick_subscript_is_forbidden() {
    assert_forbidden("let 'a[`touch PWN_b`]=1'");
}

#[test]
fn declare_i_single_quoted_backtick_subscript_is_forbidden() {
    assert_forbidden("declare -i n='a[`touch PWN_c`]'");
}

/// Control: outside an arithmetic context the single-quote exemption holds.
#[test]
fn ctl_echo_single_quoted_backtick_is_clean() {
    assert_clean("echo 'a[`b`]'");
}

/// Control: string comparison in `[[ ]]` is not arithmetic.
#[test]
fn ctl_dbracket_string_compare_single_quoted_backtick_is_clean() {
    assert_clean("[[ 'a[`b`]' == x ]]");
}
