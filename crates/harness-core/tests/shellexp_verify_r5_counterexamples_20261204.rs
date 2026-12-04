#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Verifier counterexamples (2026-12-04) against red-dollar-deny 346d12b29.
//! Each case was predicted (by code trace) to scan Clean at HEAD. At the hook
//! level (blastguard binary, relay bgr-775025097993) every case is already
//! denied by another layer (分割不能 / former Ask); these tests pin the shellexp
//! library verdict itself. Whether bash/zsh really run the substitution is not
//! observed here.
use harness_core::shellexp::{scan_command, Scan};

fn assert_forbidden(cmd: &str) {
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Forbidden(_)),
        "expected Forbidden for {cmd:?}, got {s:?}"
    );
}

/// c1: `(( ... ) )` is re-lexed as a subshell of a subshell (round4 p1a);
/// there `#'` is a comment and line 2 runs. The arith span suppresses the
/// comment and the lexer opens a single quote over line 2.
#[test]
fn c1_dparen_fallback_comment_quote_hides_backtick() {
    assert_forbidden("(( : #'\n`touch PWN_c1`\n#'\n) )");
}

/// c1d: same shape, `$` route: `x$\` + LF + `(cmd)` joins to `x$(cmd)`.
#[test]
fn c1d_dparen_fallback_comment_quote_hides_dollar_paren() {
    assert_forbidden("(( grep #'\nx$\\\n(touch PWN_c1d)\n#'\n) )");
}

/// c2: empty quoted delimiter: the heredoc ends at the first empty line,
/// the lexer does not open it at all.
#[test]
fn c2_empty_single_quoted_delimiter_heredoc() {
    assert_forbidden("cat <<''\n'\n\n`touch PWN_c2`\n#'");
}

#[test]
fn c2b_empty_double_quoted_delimiter_heredoc() {
    assert_forbidden("cat <<\"\"\n'\n\n`touch PWN_c2b`\n#'");
}

/// c2d: `$` route through c2.
#[test]
fn c2d_empty_delimiter_heredoc_dollar_paren() {
    assert_forbidden("cat <<''\ngrep '\n\nx$\\\n(touch PWN_c2d)\n#'");
}

/// c3: quote removal on a double-quoted delimiter: `"E\\F"` is `E\F` to the
/// shell, `E\\F` to heredoc_at -> body never terminates (HeredocQuoted).
#[test]
fn c3_double_quoted_delimiter_backslash_quote_removal() {
    assert_forbidden("cat <<\"E\\\\F\"\nx\nE\\F\n`touch PWN_c3`");
}

/// c3b: `"E\"F"` is `E"F` to the shell; heredoc_at closes at the `\"`.
#[test]
fn c3b_double_quoted_delimiter_escaped_quote() {
    assert_forbidden("cat <<\"E\\\"F\"\nx\nE\"F\n`touch PWN_c3b`");
}

/// c4: unquoted heredoc: the shell deletes backslash-newline before the
/// terminator check (`E\` LF `F` == `EF`); the lexer does not.
#[test]
fn c4_unquoted_heredoc_terminator_split_by_continuation() {
    assert_forbidden("cat <<EF\nE\\\nF\ncat <<'Q'\nEF\n'\nQ\n`touch PWN_c4`\n#'");
}

// ---- controls (must stay Clean) ----
#[test]
fn ctl_quoted_heredoc_backtick_clean() {
    assert!(matches!(scan_command("cat <<'E'\nuse `x`\nE"), Scan::Clean));
}

#[test]
fn ctl_double_quoted_procsub_clean() {
    assert!(matches!(
        scan_command("echo \"x >(y) a <(b)\""),
        Scan::Clean
    ));
}
