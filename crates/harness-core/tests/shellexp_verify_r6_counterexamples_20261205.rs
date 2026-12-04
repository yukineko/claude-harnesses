#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Verifier round-6 counterexamples (2026-12-05) against red-dollar-deny 6365a4b39.
//! Drafted by the verifier (opus) from a code trace; written to disk and run
//! by the main session.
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

/// P5-1 (fail-open): join_continuations deletes `\`+LF when EITHER reading
/// says Normal. Under the nested-subshell reading (the one bash uses: no
/// adjacent `))`) `x\` is a quoted-heredoc body line and is NOT joined, so the
/// heredoc ends at `E` and the backtick line runs. The arithmetic reading
/// joins it, `E` fuses into `xE`, the nested reading's body never terminates
/// (literal) and the arithmetic reading's `#'` opens a single quote over the
/// backtick: literal in both -> Clean.
#[test]
fn p5_1_union_continuation_join_erases_heredoc_terminator() {
    assert_forbidden("((cat <<'E'\nx\\\nE\n#'\n`touch PWN_p51`\n#'\n) )");
}

/// FP1: arithmetic shift whose right operand starts with `(`: the nested
/// reading sees `<<` with an empty delimiter -> whole command Forbidden.
#[test]
fn fp1_arith_shift_paren_operand_is_clean() {
    assert_clean("(( m = 1 << (2) ))");
}

/// FP2: after an arithmetic shift the nested reading opens an unquoted heredoc
/// (delimiter `3`) over the following lines; a single-quoted backtick there
/// becomes non-literal.
#[test]
fn fp2_arith_shift_then_single_quoted_backtick_is_clean() {
    assert_clean("(( n = 1 << 3 ))\necho 'a `b`'");
}

/// FP3: same, a quoted-heredoc body backtick after an arithmetic shift.
#[test]
fn fp3_arith_shift_then_quoted_heredoc_backtick_is_clean() {
    assert_clean("(( n = 1 << 3 ))\ncat <<'E'\nuse `x`\nE");
}

/// Controls.
#[test]
fn ctl_arith_increment_clean() {
    assert_clean("(( i++ ))");
}

#[test]
fn ctl_arith_shift_alone_clean() {
    assert_clean("(( n = 1 << 3 ))");
}
