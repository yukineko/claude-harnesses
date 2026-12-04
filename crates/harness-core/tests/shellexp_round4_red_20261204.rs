#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): round-4 lexer holes found at c9938a0a0. Every `forbidden`
//! case scans Clean today although the shell RUNS the substitution (observed
//! by running bash and zsh; probes in jobs/7ee2c7d1/tmp/dollar_verify5/*.sh,
//! PWN marker file created).
//!
//! p1a/p1b/p1c: `((` opening a subshell-of-subshell (not arithmetic) whose
//!   heredoc body line `# `cmd``: body is data for the heredoc but the
//!   backtick runs in the shell. Regression from arith_end.
//! p2a/p2b: `#` inside `(( ))` / `for ((;;))` arithmetic is not a comment.
//! p3: `(\<LF>( 1<<'2' ))` -- line continuation splits `((`.
//! p4/p11: line continuation splits `<<` / the heredoc delimiter.
//! p5: zsh `=(cmd)` process substitution.
//! p10 (`echo ((` LF heredoc) scans Clean but the shell reports a syntax
//!   error in both bash and zsh, so it is NOT a live hole: no assertion.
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
fn p1a_nested_subshell_heredoc_spaced_close() {
    assert_forbidden("((cat <<EOF\n# `touch PWN_p1a`\nEOF\n) )");
}

#[test]
fn p1b_dparen_closed_heredoc() {
    assert_forbidden("((cat <<EOF\n# `touch PWN_p1b`\nEOF\n))");
}

#[test]
fn p1c_nested_subshell_seq() {
    assert_forbidden("((cat) ; cat <<EOF\n# `touch PWN_p1c`\nEOF\n)");
}

#[test]
fn p2a_arith_hash_is_not_comment() {
    assert_forbidden("(( 1 #`touch PWN_p2a` ))");
}

#[test]
fn p2b_for_arith_hash_is_not_comment() {
    assert_forbidden("for (( i=0; i<1 #`touch PWN_p2b`; i++ )); do :; done");
}

#[test]
fn p3_split_dparen_continuation() {
    assert_forbidden("(\\\n( 1<<'2' ))\n`touch PWN_p3`");
}

#[test]
fn p4_split_heredoc_operator() {
    assert_forbidden("cat <\\\n<EOF\n# `touch PWN_p4`\nEOF");
}

#[test]
fn p11_split_heredoc_delimiter() {
    assert_forbidden("cat <<E\\\nOF\n`touch PWN_p11`\nEOF");
}

#[test]
fn p5_zsh_equals_process_substitution() {
    assert_forbidden("cat =(touch PWN_p5)");
}

// ---- controls (must stay Clean) ----

#[test]
fn control_comment_with_apostrophe() {
    assert_clean("echo a # it's a comment");
}

#[test]
fn control_ls_comment() {
    assert_clean("ls # note");
}

#[test]
fn control_arith_increment() {
    assert_clean("(( i++ ))");
}

#[test]
fn control_assignment_comment() {
    assert_clean("x=1 # c");
}

#[test]
fn control_grep_regex_final_dollar() {
    assert_clean("grep -c '^$' f");
}

#[test]
fn control_quoted_heredoc_plain() {
    assert_clean("cat <<'E'\nplain\nE");
}

#[test]
fn control_double_equals_word() {
    assert_clean("echo a==b");
}

#[test]
fn control_equals_in_arg() {
    assert_clean("cat a=b");
}

#[test]
fn even_backslash_comment_with_backtick_is_forbidden() {
    // `a\\` ends the word with a literal backslash; ` #` is a real comment,
    // so the shell never runs the backtick, but it is Forbidden anyway.
    // re-anchored: user ruling 2026-12-04 — backticks inside # comments are Forbidden (fail-closed)
    assert_forbidden("echo a\\\\ #`touch PWN_p8`");
}
