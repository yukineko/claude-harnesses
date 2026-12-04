#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(asklearn threshold): user ruling 2026-12-04 — "blastguard の permission
//! ログで yes にしたものは基本 allow にする". A shape with >= 1 approval, 0
//! declines and no system-harm record is learned Allow immediately, whatever
//! the number of sessions; protected config / main tree / home / undetermined
//! targets are learnable. System harm / System targets stay never-Allow; any
//! decline stays Deny. Written by a non-implementer (CLAUDE.md 2(a)).

use harness_core::asklearn::{learn, LearnedVerdict, Outcome, OutcomeRecord, Shape, TargetClass};

fn shape(class: TargetClass, verb: &str) -> Shape {
    Shape {
        rule_id: "r".into(),
        target_class: class,
        verbs: vec![verb.into()],
    }
}

fn rec(s: &Shape, sid: &str, outcome: Outcome, harm: bool) -> OutcomeRecord {
    OutcomeRecord {
        shape: s.clone(),
        session_id: sid.into(),
        outcome,
        ts: 1,
        sample_command: "cmd".into(),
        system_harm: harm,
    }
}

fn verdict(records: &[OutcomeRecord], s: &Shape) -> Option<LearnedVerdict> {
    let t = learn(records);
    t.entries
        .iter()
        .find(|e| e.shape == s.key())
        .map(|e| e.decision)
}

#[test]
fn one_approval_one_session_is_learned_allow() {
    let s = shape(TargetClass::Worktree, "rm");
    let got = verdict(&[rec(&s, "a", Outcome::Approved, false)], &s);
    assert_eq!(
        got,
        Some(LearnedVerdict::Allow),
        "one approval must learn Allow"
    );
}

#[test]
fn two_approvals_same_session_is_learned_allow() {
    let s = shape(TargetClass::Worktree, "rm");
    let r = [
        rec(&s, "a", Outcome::Approved, false),
        rec(&s, "a", Outcome::Approved, false),
    ];
    assert_eq!(verdict(&r, &s), Some(LearnedVerdict::Allow));
}

#[test]
fn never_allowed_is_true_only_for_system() {
    for c in [
        TargetClass::ProtectedConfig,
        TargetClass::MainTree,
        TargetClass::Home,
        TargetClass::Undetermined,
        TargetClass::Worktree,
        TargetClass::Scratchpad,
        TargetClass::None,
    ] {
        assert!(!c.never_allowed(), "{c:?} must be learnable");
    }
    assert!(TargetClass::System.never_allowed());
}

#[test]
fn single_approval_is_learned_allow_for_formerly_guarded_classes() {
    for c in [
        TargetClass::ProtectedConfig,
        TargetClass::MainTree,
        TargetClass::Home,
        TargetClass::Undetermined,
    ] {
        let s = shape(c, "rm");
        let got = verdict(&[rec(&s, "a", Outcome::Approved, false)], &s);
        assert_eq!(got, Some(LearnedVerdict::Allow), "{c:?}");
    }
}

// ---- unchanged guards (must be GREEN today and stay GREEN) ----

#[test]
fn system_target_is_never_learned_allow() {
    let s = shape(TargetClass::System, "rm");
    let r: Vec<_> = (0..5)
        .map(|i| rec(&s, &format!("s{i}"), Outcome::Approved, false))
        .collect();
    assert_ne!(verdict(&r, &s), Some(LearnedVerdict::Allow));
}

#[test]
fn system_harm_record_is_never_learned_allow() {
    let s = shape(TargetClass::Worktree, "rm");
    let r = [
        rec(&s, "a", Outcome::Approved, false),
        rec(&s, "b", Outcome::Approved, false),
        rec(&s, "c", Outcome::Approved, true),
    ];
    assert_ne!(verdict(&r, &s), Some(LearnedVerdict::Allow));
}

#[test]
fn any_decline_is_learned_deny_even_with_many_approvals() {
    for c in [
        TargetClass::Worktree,
        TargetClass::ProtectedConfig,
        TargetClass::Home,
    ] {
        let s = shape(c, "rm");
        let mut r: Vec<_> = (0..4)
            .map(|i| rec(&s, &format!("s{i}"), Outcome::Approved, false))
            .collect();
        r.push(rec(&s, "d", Outcome::Declined, false));
        assert_eq!(verdict(&r, &s), Some(LearnedVerdict::Deny), "{c:?}");
    }
}

#[test]
fn unresolved_verb_is_never_learned_allow() {
    let s = shape(TargetClass::Worktree, "?");
    let r = [rec(&s, "a", Outcome::Approved, false)];
    assert_ne!(verdict(&r, &s), Some(LearnedVerdict::Allow));
}
