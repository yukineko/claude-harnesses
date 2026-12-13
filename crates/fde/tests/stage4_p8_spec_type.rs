// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 8 (docs/DESIGN-fde-stage4-sources.md): `fde intake` inspects the
//! spec's type assumption BEFORE claiming anything.
//!
//! Contract under test: an `[[assumption]]` whose `statement` starts with
//! `type: <existing|new|legacy|web|harness>` must be present and known; a spec
//! with none, or with an unknown value, is refused (exit 1, restrictive side,
//! fail-closed) and NOTHING is claimed (no `backlog next --claim`, no state
//! written). `legacy` additionally requires `blocking = true`.
//!
//! IMPLEMENTER NOTE (not a test of this file): the existing intake fixtures
//! (`stage3_p8_intake.rs`, `stage3_p9_intake_done.rs`) use specs with no type
//! assumption; once this check lands they are refused. The design says "正常 spec
//! → 従来どおり登録 (既存の intake テストが全部通る)" -- those fixtures need a type
//! assumption added (a fixture update, not a weakening). The GREEN guards in this
//! file pin the accepted shapes.
//!
//! NOT proven here: that the declared type is the right one (the delegated
//! ratification's adversarial verification looks at that).

mod common;
mod stage3_p8_support;

use std::fs;

use common::{code, show, snapshot_files, stderr, Engagement};
use stage3_p8_support::{run, Stub, TASK};

fn assumption(id: &str, statement: &str, blocking: bool) -> String {
    format!(
        "\n[[assumption]]\nid = \"{id}\"\nstatement = \"{statement}\"\nbasis = \"stage4 p8 fixture\"\nreversible = true\nblocking = {blocking}\n"
    )
}

fn spec_with(extra: &str) -> (Engagement, Stub) {
    let e = Engagement::new(&[("R1", "first")]);
    let base = fs::read_to_string(&e.spec).unwrap();
    fs::write(&e.spec, format!("{base}{extra}")).unwrap();
    let s = Stub::new();
    s.next_returns(TASK);
    (e, s)
}

fn intake(e: &Engagement, s: &Stub) -> std::process::Output {
    run(
        s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    )
}

fn assert_refused_before_claim(e: &Engagement, s: &Stub, what: &str) {
    let before = snapshot_files(&e.state.path);
    let out = intake(e, s);
    assert_eq!(code(&out), Some(1), "{what}: must exit 1: {}", show(&out));
    assert!(
        !stderr(&out).trim().is_empty(),
        "{what}: a refusal must state its reason on stderr: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).contains("unrecognized subcommand"),
        "{what}: not a clap usage error: {}",
        show(&out)
    );
    assert!(
        s.calls_of("next").is_empty(),
        "{what}: the check must run BEFORE the claim; backlog was called: {:?}",
        s.calls()
    );
    assert!(s.claimed().is_empty(), "{what}: nothing may be claimed");
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "{what}: nothing may be registered"
    );
}

#[test]
#[ignore = "RED: stage-4 p8 intake does not yet require a type assumption"]
fn spec_without_any_assumption_is_refused_before_claim() {
    let (e, s) = spec_with("");
    assert_refused_before_claim(&e, &s, "no assumption at all");
}

#[test]
#[ignore = "RED: stage-4 p8 intake does not yet require a type assumption"]
fn spec_with_only_untyped_assumption_is_refused_before_claim() {
    let (e, s) = spec_with(&assumption("A1", "input is UTF-8", false));
    assert_refused_before_claim(&e, &s, "assumption without `type:` prefix");
}

#[test]
#[ignore = "RED: stage-4 p8 intake does not yet validate the type value"]
fn unknown_type_value_is_refused_before_claim() {
    let (e, s) = spec_with(&assumption("A1", "type: bogus", false));
    assert_refused_before_claim(&e, &s, "unknown type");
}

#[test]
#[ignore = "RED: stage-4 p8 intake does not yet validate the type value"]
fn type_with_wrong_case_or_empty_value_is_refused_before_claim() {
    let (e, s) = spec_with(&assumption("A1", "type: ", false));
    assert_refused_before_claim(&e, &s, "empty type value");
    let (e2, s2) = spec_with(&assumption("A1", "type: Legacy", true));
    assert_refused_before_claim(&e2, &s2, "type value with wrong case");
}

#[test]
#[ignore = "RED: stage-4 p8 intake does not yet force blocking for legacy"]
fn legacy_with_blocking_false_is_refused_before_claim() {
    let (e, s) = spec_with(&assumption("A1", "type: legacy", false));
    assert_refused_before_claim(&e, &s, "legacy with blocking=false");
}

/// Guard (passes today, must keep passing): known types with a type assumption
/// register as before.
#[test]
fn known_types_are_accepted_and_claimed() {
    for ty in ["existing", "new", "web", "harness"] {
        let (e, s) = spec_with(&assumption("A1", &format!("type: {ty}"), false));
        let out = intake(&e, &s);
        assert_eq!(code(&out), Some(0), "type {ty}: {}", show(&out));
        assert!(
            !s.calls_of("next").is_empty(),
            "type {ty}: the claim must have happened"
        );
    }
}

/// Guard: `legacy` with `blocking = true` is the accepted legacy shape.
#[test]
fn legacy_with_blocking_true_is_accepted() {
    let (e, s) = spec_with(&assumption("A1", "type: legacy", true));
    let out = intake(&e, &s);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
}
