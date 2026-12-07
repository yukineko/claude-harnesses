// integration test file: unwrap/expect allowed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Boundary and control cases for the 2026-12-07 blastguard follow-ups
//! (f5df5f78, 81a48b99, 7935b843, 0a6e0148). The main cases live in
//! `sh_followups_red_20261206.rs`, `find_exec_brace_program_red_20261206.rs` and
//! `analysis_limit_rules_migrated_red_20261204.rs`; this file pins the edges
//! and the "must NOT change" controls. Expected values were measured, not guessed.

use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

fn assert_deny(cmd: &str) {
    let d = scoped(cmd);
    assert!(
        matches!(d, Decision::Deny { .. }),
        "expected Deny, got {d:?} for {cmd:?}"
    );
}

fn assert_ask(cmd: &str) {
    let d = scoped(cmd);
    assert!(
        matches!(d, Decision::Ask { .. }),
        "expected Ask, got {d:?} for {cmd:?}"
    );
}

fn assert_not_allow(cmd: &str) {
    let d = scoped(cmd);
    assert!(
        !matches!(d, Decision::Allow),
        "expected non-Allow, got {d:?} for {cmd:?}"
    );
}

/// 81a48b99: an unrecognised head followed by a `cd` word makes the next
/// segment's cwd Unknown, so `rm -rf build` is Deny.
/// Does NOT prove: that every unknown head is handled, or that `pushd`/`popd`
/// behave the same (only `cd` is exercised).
#[test]
fn unknown_head_with_cd_makes_next_cwd_unknown() {
    assert_deny("w0 cd /tmp ; rm -rf build");
}

/// f5df5f78 + 81a48b99: unresolved command-word expansion with a `cd /` tail,
/// then `rm -rf etc` in the next segment, is Deny.
/// Does NOT prove: which of the two fixes produces the Deny.
#[test]
fn expansion_head_with_cd_root_then_rm_is_deny() {
    assert_deny("\"$X\" cd / ; rm -rf etc");
}

/// Control: no `cd` word, so the cwd is not moved and the result stays Ask.
/// Does NOT prove: that Ask is the right answer for an unknown head in general.
#[test]
fn unknown_head_without_cd_stays_ask() {
    assert_ask("w0 echo hi ; rm -rf build");
}

/// Control: `echo` is a recognised head, so the `cd` word is an argument and
/// the cwd does not move.
/// Does NOT prove: that other recognised heads (`env cd /` etc.) are exempt.
#[test]
fn recognised_head_cd_word_stays_ask() {
    assert_ask("echo cd / ; rm -rf build");
}

/// Control: a non-system-harm tail behind an unresolved expansion stays Ask.
/// Does NOT prove: that no other non-system-harm tail can reach Deny.
#[test]
fn expansion_head_non_system_harm_tail_stays_ask() {
    assert_ask("\"$X\" rm -rf ./build");
}

/// Control: a harmless tail behind an unresolved expansion stays Ask.
/// Does NOT prove: the reason text of that Ask.
#[test]
fn expansion_head_harmless_tail_stays_ask() {
    assert_ask("\"$X\" ls");
}

/// 0a6e0148: `find -execdir` with a program position that contains `{}` is
/// not Allow.
/// Does NOT prove: that the verdict is Ask rather than Deny, or the rule id.
#[test]
fn find_execdir_brace_program_is_not_allow() {
    assert_not_allow("find . -name x -execdir ./{} \\;");
}

/// 0a6e0148: quoted `'{}'` as the exec command word is not Allow.
/// Does NOT prove: `-ok`, or the `+` terminator form.
#[test]
fn find_exec_quoted_brace_program_is_not_allow() {
    assert_not_allow("find . -exec '{}' \\;");
}

/// Control: `{}` in an argument position (not the command word) stays Allow.
/// Does NOT prove: that other find -exec programs are safe (grep is just
/// one measured example).
#[test]
fn find_exec_brace_as_argument_stays_allow() {
    let d = scoped("find . -name '*.rs' -exec grep -l foo {} \\;");
    assert!(matches!(d, Decision::Allow), "expected Allow, got {d:?}");
}

/// 7935b843: the `.` source-unknown-content Deny carries the reason text of
/// rule `analysis-limit-source-unknown-content`.
/// Does NOT prove: that the reason comes from the rules file rather than a
/// legacy path with identical text (that is the migration test's job), nor
/// other `source_unknown_content` shapes.
#[test]
fn source_unknown_content_deny_has_rule_reason() {
    let d = scoped("cp a f; . f");
    match d {
        Decision::Deny(reason) => assert!(
            reason.contains("runs text this line wrote or feeds with content that cannot be read statically, so it is an unknown program"),
            "unexpected reason: {reason}"
        ),
        other => panic!("expected Deny, got {other:?}"),
    }
}
