#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(asklearn runtime guard): user ruling 2026-12-04 — past "yes" answers
//! become Allow; protected config / main tree / home / undetermined learned
//! Allow entries are honoured at runtime. System targets and system-harm calls
//! are never allowed; an analyser Deny is never overridden; a learned Deny
//! stays Deny. Written by a non-implementer (CLAUDE.md 2(a)).

use blastguard::learned::{apply_with, Applied};
use blastguard::model::Decision;
use harness_core::asklearn::{Entry, LearnedTable, LearnedVerdict, Shape, TableRead, TargetClass};

fn shape(class: TargetClass, verb: &str) -> Shape {
    Shape {
        rule_id: "r".into(),
        target_class: class,
        verbs: vec![verb.into()],
    }
}

fn table(s: &Shape, decision: LearnedVerdict, approvals: u64, declines: u64) -> TableRead {
    TableRead::Known(LearnedTable {
        version: 1,
        entries: vec![Entry {
            shape: s.key(),
            decision,
            approvals,
            declines,
            sessions: 1,
            samples: vec![],
        }],
    })
}

const CMD: Option<&str> = Some("rm build");

#[test]
fn learned_allow_is_applied_for_formerly_guarded_classes() {
    for c in [
        TargetClass::ProtectedConfig,
        TargetClass::MainTree,
        TargetClass::Home,
        TargetClass::Undetermined,
    ] {
        let s = shape(c, "rm");
        let t = table(&s, LearnedVerdict::Allow, 1, 0);
        let got = apply_with(Decision::ask("q"), &s, false, CMD, &t, &[]);
        assert!(matches!(got, Applied::Allow(_)), "{c:?}: {got:?}");
    }
}

// ---- unchanged guards (GREEN today, must stay GREEN) ----

#[test]
fn learned_allow_is_never_applied_for_system_target() {
    let s = shape(TargetClass::System, "rm");
    let t = table(&s, LearnedVerdict::Allow, 5, 0);
    let got = apply_with(Decision::ask("q"), &s, false, CMD, &t, &[]);
    assert!(
        matches!(got, Applied::Unchanged(Decision::Ask(_))),
        "{got:?}"
    );
}

#[test]
fn learned_allow_is_never_applied_for_system_harm_even_on_formerly_guarded_classes() {
    for c in [
        TargetClass::Worktree,
        TargetClass::ProtectedConfig,
        TargetClass::Home,
    ] {
        let s = shape(c, "rm");
        let t = table(&s, LearnedVerdict::Allow, 5, 0);
        let got = apply_with(Decision::ask("q"), &s, true, CMD, &t, &[]);
        assert!(
            matches!(got, Applied::Unchanged(Decision::Ask(_))),
            "{c:?}: {got:?}"
        );
    }
}

#[test]
fn analyser_deny_is_never_overridden_by_a_learned_allow() {
    for c in [
        TargetClass::Worktree,
        TargetClass::ProtectedConfig,
        TargetClass::MainTree,
        TargetClass::Home,
        TargetClass::Undetermined,
        TargetClass::System,
    ] {
        let s = shape(c, "rm");
        let t = table(&s, LearnedVerdict::Allow, 5, 0);
        let d = Decision::deny("no");
        let got = apply_with(d.clone(), &s, false, CMD, &t, &[]);
        assert_eq!(got, Applied::Unchanged(d), "{c:?}");
    }
}

#[test]
fn allow_entry_recording_a_decline_is_not_honoured() {
    let s = shape(TargetClass::ProtectedConfig, "rm");
    let t = table(&s, LearnedVerdict::Allow, 5, 1);
    let got = apply_with(Decision::ask("q"), &s, false, CMD, &t, &[]);
    assert!(
        matches!(got, Applied::Unchanged(Decision::Ask(_))),
        "{got:?}"
    );
}

#[test]
fn learned_deny_still_denies_formerly_guarded_classes() {
    let s = shape(TargetClass::ProtectedConfig, "rm");
    let t = table(&s, LearnedVerdict::Deny, 0, 1);
    let got = apply_with(Decision::ask("q"), &s, false, CMD, &t, &[]);
    assert!(matches!(got, Applied::Deny(_)), "{got:?}");
}
