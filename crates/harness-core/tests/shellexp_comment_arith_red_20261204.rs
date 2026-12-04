#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): lexer misreads found after 0.2.147.
//!
//! A: an escaped boundary byte (`\ ` `\;` `\|` `\&` `\(` `\)` `\<` `\>`) is
//!    a literal word byte, NOT a word boundary, so a following `#` is not a
//!    comment and the backtick / `<(` after it runs (observed bash+zsh:
//!    `echo a\ #` + backtick(echo PWN1) prints `a #PWN1`; `cat a\ #<(id)`
//!    runs the process substitution; `echo a\;#`+backtick prints `a;#PWN5`).
//! B: `(( 1<<'2' ))` is arithmetic, not a quoted heredoc; the next line's
//!    substitution is executed (observed bash+zsh: PWN2 / PWN2b).
//! Controls: genuine comments / heredoc data / regex-final `$` stay Clean.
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
fn a_escaped_space_hash_backtick() {
    assert_forbidden("echo a\\ #`echo PWN1`");
}

#[test]
fn a_escaped_space_hash_process_subst() {
    assert_forbidden("cat a\\ #<(id)");
}

#[test]
fn a_escaped_semicolon_hash_backtick() {
    assert_forbidden("echo a\\;#`echo PWN5`");
}

#[test]
fn a_escaped_pipe_hash_backtick() {
    assert_forbidden("echo a\\|#`echo PWN`");
}

#[test]
fn a_escaped_amp_hash_backtick() {
    assert_forbidden("echo a\\&#`echo PWN`");
}

#[test]
fn a_escaped_lparen_hash_backtick() {
    assert_forbidden("echo a\\(#`echo PWN`");
}

#[test]
fn a_escaped_rparen_hash_backtick() {
    assert_forbidden("echo a\\)#`echo PWN`");
}

#[test]
fn a_escaped_lt_hash_backtick() {
    assert_forbidden("echo a\\<#`echo PWN`");
}

#[test]
fn a_escaped_gt_hash_backtick() {
    assert_forbidden("echo a\\>#`echo PWN`");
}

#[test]
fn a_escaped_space_hash_dollar_paren() {
    assert_forbidden("echo a\\ #$(id)");
}

#[test]
fn b_arith_quoted_shift_then_backtick_next_line() {
    assert_forbidden("(( x = 1<<'2' ))\necho `id`");
}

#[test]
fn b_arith_quoted_shift_then_process_subst_next_line() {
    assert_forbidden("(( x = 1<<'2' ))\ncat <(id)");
}

#[test]
fn b_arith_quoted_shift_then_dollar_paren_next_line() {
    assert_forbidden("(( x = 1<<'2' ))\necho $(id)");
}

#[test]
fn b_arith_expansion_quoted_shift_then_backtick_next_line() {
    assert_forbidden("echo $((1<<'2'))\necho `id`");
}

// ---- controls (must stay Clean) ----

#[test]
fn control_real_comment_with_words() {
    // `echo a # comment with $x` is Forbidden today (any `$` outside the
    // regex exemption), so the control uses a `$`-free comment.
    assert_clean("echo a # comment with words");
}

#[test]
fn control_comment_with_apostrophe() {
    assert_clean("ls # it's fine");
}

#[test]
fn control_assignment_then_comment() {
    assert_clean("x=1 # note");
}

#[test]
fn control_arith_increment() {
    assert_clean("(( i++ ))");
}

#[test]
fn control_quoted_heredoc_data() {
    // `$x` inside a quoted heredoc is Forbidden today (observed), so the
    // control uses `$`-free data.
    assert_clean("cat <<'E'\nplain data\nE");
}

#[test]
fn control_grep_regex_final_dollar() {
    assert_clean("grep -c '^$' f");
}

#[test]
fn control_escaped_space_without_hash_substitution_free() {
    assert_clean("echo a\\ b");
}

#[test]
fn real_comment_after_space_with_backtick_is_forbidden() {
    // re-anchored: user ruling 2026-12-04 — backticks inside # comments are Forbidden (fail-closed)
    assert_forbidden("echo a #`echo not-run`");
}
