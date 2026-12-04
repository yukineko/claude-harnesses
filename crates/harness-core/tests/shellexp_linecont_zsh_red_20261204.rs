#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): fail-opens found by the verifier on fix ba2492176.
//!
//! F1: backslash-newline after `$` is a line continuation the shell deletes,
//!     so the byte after it is what the shell really sees after `$`
//!     (observed bash/zsh: `$<LF>(id)` runs `id`, `$<LF>#` expands `$#`).
//! F2: zsh expands `$~NAME` (observed: zsh prints `a` for `a$~`).
//! F3: (lexer) backslash-newline before `#` / `<(` is a continuation, so the
//!     `#` is not a comment and the substitution runs (observed `x#PWNED3`).
//! Controls: genuine regex-final `$` for trusted consumers stays Clean.
use harness_core::shellexp::{scan_command, Scan};

fn assert_forbidden(cmd: &str) {
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Forbidden(_)),
        "expected Forbidden for {cmd:?}: {s:?}"
    );
}

fn assert_clean(cmd: &str) {
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Clean),
        "expected Clean for {cmd:?}: {s:?}"
    );
}

// ---- F1: line continuation after `$` ----

#[test]
fn f1_sed_paren_delim_cmdsub_after_linecont() {
    assert_forbidden("sed \"s(x$\\\n(id)(y(\" f");
}

#[test]
fn f1_grep_cmdsub_after_linecont() {
    assert_forbidden("grep x$\\\n(id) f");
}

#[test]
fn f1_sed_hash_delim_dollar_hash_after_linecont() {
    assert_forbidden("sed \"s#x$\\\n#y#\" f");
}

#[test]
fn f1_perl_bang_after_linecont() {
    assert_forbidden("perl -ne \"print if m!x$\\\n!\" f");
}

#[test]
fn f1_grep_space_quoted_after_linecont() {
    assert_forbidden("grep x$\\\n' ' f");
}

// ---- F2: zsh `$~NAME` ----

#[test]
fn f2_sed_double_quoted_tilde_delim() {
    assert_forbidden("sed \"s~x$~PWD~\" f");
}

#[test]
fn f2_sed_unquoted_tilde_delim() {
    assert_forbidden("sed s~x$~HOME~ f");
}

#[test]
fn f2_perl_double_quoted_tilde_delim() {
    assert_forbidden("perl -pe \"s~x$~PWD~\" f");
}

// ---- F3: lexer, continuation before `#` / `<(` ----

#[test]
fn f3_linecont_hash_is_not_comment_backtick() {
    assert_forbidden("echo x\\\n#`id`");
}

#[test]
fn f3_linecont_hash_procsub() {
    assert_forbidden("cat x\\\n#<(id)");
}

// ---- controls: must stay Clean ----

#[test]
fn control_grep_e_anchors() {
    assert_clean("grep -E '^a|b$'");
}

#[test]
fn control_rg_foo_dollar() {
    assert_clean("rg 'foo$'");
}

#[test]
fn control_sed_n_address() {
    assert_clean("sed -n '/x$/p'");
}

#[test]
fn control_sed_trailing_spaces() {
    assert_clean("sed 's/ *$//'");
}

#[test]
fn control_awk_empty_line() {
    assert_clean("awk '/^$/'");
}

#[test]
fn control_grep_c_empty() {
    assert_clean("grep -c '^$'");
}

#[test]
fn control_sed_single_quoted_tilde_delim() {
    assert_clean("sed 's~x$~y~' f");
}

#[test]
fn control_sed_double_quoted_hash_delim_literal_end() {
    // `$#` in double quotes is expanded by the shell, so this must NOT be
    // Clean; asserted Forbidden (was already covered by regex_delim RED).
    assert_forbidden("sed \"s#x$#y#\" f");
}

#[test]
fn control_grep_single_quoted_backslash_z() {
    assert_clean("grep 'a$\\z'");
}
