#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Verifier round-7 counterexamples (2026-12-05) against red-dollar-deny c1e1c98c2.
//! Drafted by the verifier (opus) from a code trace; written to disk and run
//! by the main session.
//!
//! Root cause (r7a/r7b): bash decides `((` is arithmetic when the paren
//! matching the SECOND `(` is immediately followed by `)`. arith_end instead
//! checks that the paren closing the FIRST `(` is preceded by `)`. In
//! `(( a ) ; ... (b))` bash re-reads as nested subshells (second paren closes
//! at `a )`, next byte is a space) while arith_end makes the whole span opaque
//! arithmetic; the span hides a bash comment / quoted heredoc opener and the
//! lexer's `'` after the span covers a line bash executes.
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

/// r7a: `# (b))'` is a comment for bash (nested reading); arith_end ends the
/// opaque span at `(b))` and the lexer opens `'` over the backtick line.
#[test]
fn r7a_forged_dparen_close_in_comment_hides_backtick() {
    assert_forbidden("(( a ) ; : # (b))'\n`touch PWN_r7a`\n#'\n)");
}

/// r7b: the forged `))` is a quoted-heredoc body line for bash; the heredoc
/// opener sits inside the opaque span so the lexer never opens it, and its
/// `'` after the span covers the line bash runs after the terminator `E`.
#[test]
fn r7b_forged_dparen_close_in_heredoc_body_hides_backtick() {
    assert_forbidden("(( a ) ; cat <<'E'\n(b))\n'\nE\n`touch PWN_r7b`\n#'\n)");
}

/// Controls: real arithmetic and real nested subshells stay Clean.
#[test]
fn ctl_nested_subshells_without_substitution_clean() {
    assert_clean("(( a ) ; (b))");
}

#[test]
fn ctl_arith_then_quoted_heredoc_backtick_clean() {
    assert_clean("(( n = 1 << 3 ))\ncat <<'E'\nuse `x`\nE");
}
