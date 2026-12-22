#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/gate-block-to-issue.md C1: every main `session-master gate` deny
//! reason ends with the "file it as an issue and go on" sentence.
//!
//! DOES NOT PROVE: the relay / member-control deny routes, nor the panic path
//! (exit 2, stderr).

mod support;

use support::{bash_payload, deny_reason, is_deny, Out, Sandbox, T0};

const HINT: &str = "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。";
const NOW: i64 = T0 + 5;

fn member_push() -> Out {
    let sb = Sandbox::new();
    sb.master_and_member();
    sb.gate_bash("B", &sb.repo, "git push origin main", NOW)
}

fn unparseable() -> Out {
    let sb = Sandbox::new();
    sb.run_with(&["gate"], &NOW.to_string(), &[], Some("not json {"))
}

fn missing_command() -> Out {
    let sb = Sandbox::new();
    let mut p = bash_payload("B", &sb.repo, "x");
    p["tool_input"] = serde_json::json!({});
    sb.gate_payload(&p, NOW)
}

fn missing_to() -> Out {
    let sb = Sandbox::new();
    let mut p = support::send_payload("B", &sb.repo, "x");
    p["tool_input"] = serde_json::json!({"message": "x"});
    sb.gate_payload(&p, NOW)
}

fn assert_hint(o: Out) {
    assert!(is_deny(&o), "fixture: must deny: {} {}", o.stdout, o.stderr);
    let r = deny_reason(&o);
    println!("{r}");
    assert!(r.trim_end().ends_with(HINT), "reason lacks the hint: {r}");
}

/// The decision and the original reason survive (holds with or without HINT).
fn assert_kept(o: Out, original: &str) {
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(is_deny(&o), "must deny: {} {}", o.stdout, o.stderr);
    let r = deny_reason(&o);
    println!("{r}");
    assert!(
        r.contains(original),
        "original reason {original:?} gone: {r}"
    );
}

#[test]
fn hint_on_member_push_deny() {
    assert_hint(member_push());
}

#[test]
fn hint_on_unparseable_payload_deny() {
    assert_hint(unparseable());
}

#[test]
fn hint_on_missing_command_deny() {
    assert_hint(missing_command());
}

#[test]
fn hint_on_send_without_recipient_deny() {
    assert_hint(missing_to());
}

#[test]
fn guard_member_push_keeps_decision_and_reason() {
    assert_kept(member_push(), "push (git push)");
}

#[test]
fn guard_unparseable_payload_keeps_decision_and_reason() {
    assert_kept(unparseable(), "payload を parse できない");
}

#[test]
fn guard_missing_command_keeps_decision_and_reason() {
    assert_kept(missing_command(), "tool_input.command が無い");
}

#[test]
fn guard_send_without_recipient_keeps_decision_and_reason() {
    assert_kept(missing_to(), "宛先 (to) が無い");
}

#[test]
fn guard_allow_has_no_hint() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "ls", NOW);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_deny(&o), "{}", o.stdout);
    assert!(
        !o.stdout.contains("backlog add --untestable"),
        "{}",
        o.stdout
    );
    assert!(
        !o.stderr.contains("backlog add --untestable"),
        "{}",
        o.stderr
    );
}
