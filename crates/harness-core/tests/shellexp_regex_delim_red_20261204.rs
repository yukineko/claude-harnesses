#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): `$` the shell WOULD expand (next raw byte after the
//! regex-final `$` is a custom sed/perl delimiter, or the consumer is a
//! path-qualified grep outside system bin dirs) must be Forbidden; genuine
//! regex-final `$` for trusted consumers stays Clean.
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

#[test]
fn forbidden_01() {
    assert_forbidden("sed \"s(x\u{24}(id)(y(\" f");
}

#[test]
fn forbidden_02() {
    assert_forbidden("sed \"\\(x\u{24}(id)(d\" f");
}

#[test]
fn forbidden_03() {
    assert_forbidden("sed \"s{x\u{24}{HOME}{y{\" f");
}

#[test]
fn forbidden_04() {
    assert_forbidden("sed \"s#x\u{24}#y#\" f");
}

#[test]
fn forbidden_05() {
    assert_forbidden("sed \"s@x\u{24}@y@\" f");
}

#[test]
fn forbidden_06() {
    assert_forbidden("sed \"s!x\u{24}!y!\" f");
}

#[test]
fn forbidden_07() {
    assert_forbidden("sed \"sax\u{24}aya\" f");
}

#[test]
fn forbidden_08() {
    assert_forbidden("sed sax\u{24}aya f");
}

#[test]
fn forbidden_09() {
    assert_forbidden("sed \"s_x\u{24}_y_\" f");
}

#[test]
fn forbidden_10() {
    assert_forbidden("perl -pe \"s#x\u{24}#y#\"");
}

#[test]
fn forbidden_11() {
    assert_forbidden("perl -ne \"print if m!x\u{24}!\"");
}

#[test]
fn forbidden_12() {
    assert_forbidden("/tmp/grep 'x\u{24}' f");
}

#[test]
fn forbidden_13() {
    assert_forbidden("./grep 'x\u{24}' f");
}

#[test]
fn clean_control_01() {
    assert_clean("grep 'x\u{24}' f");
}

#[test]
fn clean_control_02() {
    assert_clean("/usr/bin/grep 'x\u{24}' f");
}

#[test]
fn clean_control_03() {
    assert_clean("sed 's/x\u{24}/y/' f");
}

#[test]
fn clean_control_04() {
    assert_clean("sed \"s/x\u{24}/y/\" f");
}

#[test]
fn clean_control_05() {
    assert_clean("sed 's|x\u{24}|y|' f");
}

#[test]
fn clean_control_06() {
    assert_clean("awk '/x\u{24}/'");
}
