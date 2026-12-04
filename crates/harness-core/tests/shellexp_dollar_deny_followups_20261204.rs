#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Follow-ups to the `$` deny rule (2026-12-04), via
//! `harness_core::shellexp::scan_command`.
//!  1 single-arg jq `split("x$")` is a literal separator, not a regex: Forbidden
//!  2 two-arg jq `split("x$"; "g")` is a regex: Clean
//!  3 `/usr/bin/grep 'x$' f` (path-qualified grep, regex): Clean
//!  4 `git -C d grep 'x$'` (git grep, regex): Clean
//!  5 `grep 'x$' f`: Clean (control)
use harness_core::shellexp::{scan_command, Scan};

fn assert_clean(cmd: &str) {
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Clean),
        "expected Clean for {cmd:?}: {s:?}"
    );
}

#[test]
fn jq_single_arg_split_dollar_is_forbidden() {
    let cmd = "jq 'split(\"x\u{24}\")'";
    let s = scan_command(cmd);
    assert!(
        matches!(s, Scan::Forbidden(_)),
        "expected Forbidden for {cmd:?}: {s:?}"
    );
}

#[test]
fn jq_two_arg_split_regex_dollar_is_clean() {
    assert_clean("jq 'split(\"x\u{24}\"; \"g\")'");
}

#[test]
fn path_qualified_grep_dollar_anchor_is_clean() {
    assert_clean("/usr/bin/grep 'x\u{24}' f");
}

#[test]
fn git_dash_c_grep_dollar_anchor_is_clean() {
    assert_clean("git -C d grep 'x\u{24}'");
}

#[test]
fn control_plain_grep_dollar_anchor_is_clean() {
    assert_clean("grep 'x\u{24}' f");
}
