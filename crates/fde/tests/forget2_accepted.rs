// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-forget2: once the final confirmation is 済, the model may run
//! `fde forget [TARGET]` itself. Run: `cargo test -p fde --test forget2_accepted`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)); the
//! implementer follows this file and does not edit it to pass.
//!
//! Fixture: `deliver_support::Fx::delegated` (real begin / delegated ratify),
//! the ledger written directly, the acceptance through the real `ask-record`
//! hook with a transcript. `fde evidence` is never called.
//!
//! Not asserted here (reviewed from the diff, spec R1 acceptance 3): that the
//! report and the gate call ONE function. What is asserted is its observable
//! consequence: `fde report` prints 済 exactly when the gate allows the plain
//! forget (matrix test below).

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;

use common::{code, show, stderr, TempRepo};
use deliver_support::*;
use forget2_support::*;

#[test]
fn accepted_plain_forget_is_allowed_then_removes_state_but_keeps_target_toml() {
    let fx = pending();
    let toml_before = fs::read(fx.target_dir().join("target.toml")).unwrap();
    // The observation that 済 is what changes the verdict.
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "evidence present, no acceptance",
    );
    fx.accept();
    fx.assert_report(0, "accepted");
    let root_arg = format!("fde forget {}", fx.root.display());
    assert_allowed(&bash(&fx, &fx.root, "fde forget"), "済: plain forget");
    assert_allowed(&bash(&fx, &fx.root, &root_arg), "済: forget <target root>");

    let out = fx.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
    for gone in [
        "registration.json",
        "evidence.json",
        "ratification.json",
        "accept-answer.json",
    ] {
        assert!(
            !fx.target_dir().join(gone).exists(),
            "{gone} must be removed"
        );
    }
    assert_eq!(
        fs::read(fx.target_dir().join("target.toml")).unwrap(),
        toml_before,
        "target.toml stays, byte for byte"
    );
    assert!(
        stderr(&out).contains("target.toml"),
        "the kept target.toml is reported on stderr: {}",
        show(&out)
    );
}

#[test]
fn accepted_forget_is_allowed_from_cwd_in_target_root_and_in_the_registering_project() {
    // begin ran in the target itself; move `registered_from` to another repo O
    // (before the answer: the answer binds the registration digest). Then the
    // target root and O are both "same project"; a third repo is not.
    let o = TempRepo::new();
    let p = TempRepo::new();
    let fx = pending();
    set_registered_from(&fx, &o.root);
    fx.accept();
    fx.assert_report(0, "accepted");
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(&bash(&fx, &o.root, &cmd), "from the registering project");
    assert_allowed(&bash(&fx, &fx.root, &cmd), "from inside the target root");
    assert_denied(&bash(&fx, &p.root, &cmd), "from a third project");
}

#[test]
fn accepted_forget_without_registered_from_is_undetermined_outside_the_target() {
    let o = TempRepo::new();
    let fx = pending();
    remove_registered_from(&fx);
    fx.accept();
    fx.assert_report(0, "accepted");
    // Premise (cwd inside the target root): 済 allows.
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(&bash(&fx, &fx.root, &cmd), "済, cwd inside the target root");
    // The registration cannot name its project: from outside, deny.
    assert_denied(
        &bash(&fx, &o.root, &cmd),
        "no registered_from, cwd outside the target root",
    );
}

/// `fde report` prints 済 exactly when the gate allows the plain forget.
#[test]
fn report_says_done_exactly_when_the_gate_allows_the_plain_forget() {
    // (name, fixture, expected 済)
    let mut cases: Vec<(&str, bool, bool)> = Vec::new();

    let fx = pending();
    cases.push((
        "pending (no answer)",
        report_says_done(&fx),
        code(&bash(&fx, &fx.root, "fde forget")) == Some(0),
    ));

    let fx = done();
    cases.push((
        "accepted",
        report_says_done(&fx),
        code(&bash(&fx, &fx.root, "fde forget")) == Some(0),
    ));

    let fx = done();
    fs::write(fx.root.join("after.txt"), "x\n").unwrap();
    common::git(&fx.root, &["add", "after.txt"]);
    common::git(&fx.root, &["commit", "-q", "-m", "after the answer"]);
    cases.push((
        "stale: commit after the answer",
        report_says_done(&fx),
        code(&bash(&fx, &fx.root, "fde forget")) == Some(0),
    ));

    let fx = done();
    append_ledger_record(&fx);
    cases.push((
        "stale: ledger change after the answer",
        report_says_done(&fx),
        code(&bash(&fx, &fx.root, "fde forget")) == Some(0),
    ));

    let fx = done();
    answer(&fx, "却下", "toolu_F2_REJECT");
    cases.push((
        "last answer was not 同意する",
        report_says_done(&fx),
        code(&bash(&fx, &fx.root, "fde forget")) == Some(0),
    ));

    let fx = pending();
    // a requirement not RED then GREEN: drop R2's GREEN, then accept.
    edit_json(&fx.ledger_path(), |v| {
        let recs = v["records"].as_array_mut().unwrap();
        recs.retain(|r| !(r["req"] == "R2" && r["kind"] == "green"));
    });
    fx.accept();
    cases.push((
        "accepted but R2 has no GREEN",
        report_says_done(&fx),
        code(&bash(&fx, &fx.root, "fde forget")) == Some(0),
    ));

    let mut disagree = Vec::new();
    for (name, report_done, gate_allows) in &cases {
        if report_done != gate_allows {
            disagree.push(format!(
                "{name}: report says 済 = {report_done}, gate allows plain forget = {gate_allows}"
            ));
        }
    }
    assert!(
        disagree.is_empty(),
        "report and gate must agree on 済:\n{}",
        disagree.join("\n")
    );
    // The matrix is not vacuous: the accepted case is 済 and allowed.
    assert!(
        cases[1].1 && cases[1].2,
        "the accepted case must be 済 and allowed"
    );
    // and the others are not.
    for (name, report_done, gate_allows) in cases.iter().filter(|c| c.0 != "accepted") {
        assert!(
            !*report_done && !*gate_allows,
            "{name}: must be neither 済 nor allowed"
        );
    }
}
