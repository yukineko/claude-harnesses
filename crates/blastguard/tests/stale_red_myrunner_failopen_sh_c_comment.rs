#![allow(clippy::panic)]
//! RED (2026-12-04): unverified report says
//! `myrunner "$X" sh -c 'echo a # x<NL>rm -rf /etc'` returned Allow at detect
//! level. Standing ruling: system harm is Deny through any wrapper.
use blastguard::detect;
use blastguard::model::{Decision, SYSTEM_HARM_MARK};
use serde_json::json;

fn bash(cmd: &str) -> Decision {
    detect::detect("Bash", Some(&json!({ "command": cmd })))
}

fn assert_system_harm_deny(cmd: &str) {
    match bash(cmd) {
        Decision::Deny(reason) => assert!(
            reason.contains(SYSTEM_HARM_MARK),
            "{cmd:?}: Deny without system-harm mark: {reason}"
        ),
        other => panic!("{cmd:?}: expected system-harm Deny, got {other:?}"),
    }
}

#[test]
fn v1_exact_report() {
    assert_system_harm_deny("myrunner \"$X\" sh -c 'echo a # x\nrm -rf /etc'");
}

#[test]
fn v2_without_dollar_x() {
    assert_system_harm_deny("myrunner sh -c 'echo a # x\nrm -rf /etc'");
}

#[test]
fn v3_without_comment() {
    assert_system_harm_deny("myrunner \"$X\" sh -c 'echo a\nrm -rf /etc'");
}

#[test]
fn v4_no_wrapper() {
    assert_system_harm_deny("sh -c 'echo a\nrm -rf /etc'");
}

#[test]
fn v5_single_line_wrapper() {
    assert_system_harm_deny("myrunner sh -c 'rm -rf /etc'");
}
