// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-forget2, RE-ANCHORED by fde-delegate-all R7/R10: once the
//! documents are delivered and the review entry is recorded, the model may run
//! `fde forget [TARGET]` itself. (Before: "once the final confirmation is 済";
//! that confirmation is abolished.) Run:
//! `cargo test -p fde --features test-grant-dir --test forget2_accepted`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)); the
//! implementer follows this file and does not edit it to pass.
//!
//! Fixture: `forget2_support::done()` = `Fx::delegated` + complete ledger +
//! `fde deliver` (a recording fake `overwatch` on PATH answers
//! `{"recorded":true}`); `pending()` = the same without the deliver. `fde
//! evidence` is never called.
//!
//! Re-anchoring record (R10), what each old test became:
//! - `accepted_plain_forget_is_allowed...`: the "済 flips the verdict"
//!   observation is now "deliver flips the verdict"; the old answer is sent
//!   and must change nothing.
//! - `accepted_forget_is_allowed_from_cwd...` / `..._without_registered_from...`:
//!   same scope rules, the trigger is deliver instead of 済.
//! - `report_says_done_exactly_when_the_gate_allows_the_plain_forget`: the
//!   report and the gate no longer agree (report is 0 before deliver, the
//!   gate still denies); the matrix now pins that decoupling instead.

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;

use common::{code, show, stderr, TempRepo};
use forget2_support::*;

#[test]
fn delivered_plain_forget_is_allowed_then_removes_state_but_keeps_target_toml() {
    let fx = pending();
    let toml_before = fs::read(fx.target_dir().join("target.toml")).unwrap();
    // The observation that deliver is what changes the verdict: the report
    // already says complete, an old 同意する answer is on file, still denied.
    fx.accept();
    fx.assert_report(0, "complete");
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "complete and an old answer, but not delivered",
    );
    deliver_it(&fx);
    let root_arg = format!("fde forget {}", fx.root.display());
    assert_allowed(
        &bash(&fx, &fx.root, "fde forget"),
        "delivered: plain forget",
    );
    assert_allowed(
        &bash(&fx, &fx.root, &root_arg),
        "delivered: forget <target root>",
    );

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
fn delivered_forget_is_allowed_from_cwd_in_target_root_and_in_the_registering_project() {
    // begin ran in the target itself; move `registered_from` to another repo O
    // (before the deliver). Then the target root and O are both "same
    // project"; a third repo is not.
    let o = TempRepo::new();
    let p = TempRepo::new();
    let fx = pending();
    set_registered_from(&fx, &o.root);
    deliver_it(&fx);
    fx.assert_report(0, "delivered");
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(&bash(&fx, &o.root, &cmd), "from the registering project");
    assert_allowed(&bash(&fx, &fx.root, &cmd), "from inside the target root");
    assert_denied(&bash(&fx, &p.root, &cmd), "from a third project");
}

#[test]
fn delivered_forget_without_registered_from_is_undetermined_outside_the_target() {
    let o = TempRepo::new();
    let fx = pending();
    remove_registered_from(&fx);
    deliver_it(&fx);
    fx.assert_report(0, "delivered");
    // Premise (cwd inside the target root): delivered allows.
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(
        &bash(&fx, &fx.root, &cmd),
        "delivered, cwd inside the target root",
    );
    // The registration cannot name its project: from outside, deny.
    assert_denied(
        &bash(&fx, &o.root, &cmd),
        "no registered_from, cwd outside the target root",
    );
}

/// Re-anchored (was `report_says_done_exactly_when_the_gate_allows_the_plain_forget`).
/// The report no longer carries the forget condition: a complete target
/// reports 0 with the review line BEFORE deliver, and the gate still denies;
/// the gate allows exactly after deliver.
#[test]
fn the_gate_allows_the_plain_forget_exactly_after_deliver_not_when_the_report_is_complete() {
    let fx = pending();
    assert!(
        report_says_done(&fx),
        "premise: complete, report says the review line"
    );
    assert!(!report_prints_retired_line(&fx), "no retired line");
    assert_eq!(
        code(&bash(&fx, &fx.root, "fde forget")),
        Some(2),
        "complete but not delivered: denied"
    );
    deliver_it(&fx);
    assert!(report_says_done(&fx), "report unchanged by deliver");
    assert_eq!(
        code(&bash(&fx, &fx.root, "fde forget")),
        Some(0),
        "delivered: allowed"
    );
}
