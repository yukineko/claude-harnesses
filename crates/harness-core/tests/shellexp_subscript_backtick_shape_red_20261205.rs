#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (user ruling 2026-12-05, refined): a single-quoted string holding a
//! backtick inside `[ … ]` (subscript form) is Forbidden by SHAPE, whatever
//! the command. Cases F1-F8 from the verifier (opus) of 7d427e449; bash
//! 3.2.57 was observed (main session, relay bgr-59cae9ceafa8) executing the
//! backtick for [[ -eq ]], let, unset, read, declare 'a[..]=1',
//! `declare -i n; n='a[..]'` and `y=( ['..']=1 )`.
//! Written by the main session (author != implementer).
//!
//! DOES NOT PROVE: bash 4/5 or zsh behaviour.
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
fn f1_function_keyword_body_dbracket() {
    assert_forbidden("function f { [[ 'a[`touch P`]' -eq 0 ]]; }; f");
}

#[test]
fn f1b_function_keyword_body_let() {
    assert_forbidden("function f { let 'a[`touch P`]=1'; }; f");
}

#[test]
fn f2_time_p_dbracket() {
    assert_forbidden("time -p [[ 'a[`touch P`]' -eq 0 ]]");
}

#[test]
fn f3_redirect_prefix_let() {
    assert_forbidden(">out let 'a[`touch P`]=1'");
}

#[test]
fn f3b_redirect_prefix_declare_i() {
    assert_forbidden("2>err declare -i n='a[`touch P`]'");
}

#[test]
fn f4_command_p_let() {
    assert_forbidden("command -p let 'a[`touch P`]=1'");
}

#[test]
fn f5_coproc_let() {
    assert_forbidden("coproc let 'a[`touch P`]=1'");
}

#[test]
fn f6_declare_ai_compound_array() {
    assert_forbidden("declare -ai a=('a[`touch P`]')");
}

#[test]
fn f6b_local_i_compound_array() {
    assert_forbidden("f() { local -i a=('a[`touch P`]'); }; f");
}

#[test]
fn f7_declare_i_then_plain_assignment() {
    assert_forbidden("declare -i n; n='a[`touch P`]'");
}

#[test]
fn f8_unset_subscript() {
    assert_forbidden("unset 'a[`touch P`]'");
}

#[test]
fn f8_compound_array_quoted_subscript() {
    assert_forbidden("y=( ['`touch P`']=1 )");
}

#[test]
fn f8_read_subscript() {
    assert_forbidden("read 'a[`touch P`]' < /dev/null");
}

#[test]
fn f8_declare_subscript_assignment_no_i() {
    assert_forbidden("declare 'a[`touch P`]=1'");
}

#[test]
fn ctl_heredoc_after_let_line() {
    assert_clean("let n=1\ncat <<'EOF'\n`x`\nEOF");
}

#[test]
fn ctl_next_command_after_local_i() {
    assert_clean("local -i n=0; echo 'a`b`'");
}

#[test]
fn ctl_git_commit_message() {
    assert_clean("git commit -m 'use `let` here'");
}

#[test]
fn ctl_printf_text() {
    assert_clean("printf '%s\\n' 'a`b`'");
}

#[test]
fn ctl_dbracket_string_then_echo() {
    assert_clean("[[ a == b ]] && echo '`x`'");
}

/// FP1 (verifier, CONFIRMED at 7d427e449): a string operand beside -eq in the
/// same [[ ]] has no subscript, so it stays Clean.
#[test]
fn fp1_string_operand_beside_eq_in_same_dbracket() {
    assert_clean("[[ 1 -eq 1 && 'a`b`' == c ]]");
}
