// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R7 of spec fde-delegate-all: the final confirmation (最終確認 / 同意する) is
//! abolished. Run:
//! `cargo test -p fde --features test-grant-dir --test final_confirmation_abolished`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Fixture: `deliver_support::Fx::delegated` (real begin / delegated ratify),
//! the ledger written directly (`fde evidence` is never called), a recording
//! fake `overwatch` on PATH (R8 makes deliver record the review entry).
//!
//! Not asserted here: that deliver's recording of the entry happens at report
//! exit 0 rather than at deliver (R8, postreview_entry.rs); that the
//! `[fde-accept:...]` code path is gone from src/ (a code-deletion property,
//! observed only as "an old answer changes nothing").

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;

use common::{code, show, stdout};
use deliver_support::*;
use forget2_support::*;

fn complete_delegated() -> Fx {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fs::write(
        fx.target_dir().join("target.toml"),
        "ratify = \"delegated-reversible\"\n",
    )
    .unwrap();
    fx
}

#[test]
fn complete_delegated_target_reports_zero_with_the_review_line_and_no_accept_record() {
    let fx = complete_delegated();
    assert!(
        !fx.target_dir().join("accept-answer.json").exists(),
        "premise: no accept-answer record exists"
    );
    let r = fx.report();
    assert_eq!(code(&r), Some(0), "report exits 0: {}", show(&r));
    let out = stdout(&r);
    assert!(
        out.contains(REVIEW),
        "report prints {REVIEW:?}: {}",
        show(&r)
    );
    assert!(
        !out.contains(PENDING),
        "report must not print {PENDING:?}: {}",
        show(&r)
    );
    assert!(
        !out.contains(OLD_DONE),
        "report must not print {OLD_DONE:?} either: {}",
        show(&r)
    );
}

#[test]
fn deliver_accepts_a_delegated_target_without_any_accept_record() {
    let fx = complete_delegated();
    fx.assert_review_waiting("no accept record");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    for n in NAMES {
        assert!(od.path.join(n).is_file(), "{n} is written");
    }
}

#[test]
fn an_old_accept_answer_is_ignored_it_changes_nothing() {
    let fx = complete_delegated();
    // The real hook, an old-style 同意する answer.
    fx.accept();
    assert!(
        !fx.target_dir().join("accept-answer.json").exists(),
        "the accept path is removed: ask-record must not write accept-answer.json"
    );
    fx.assert_review_waiting("after an old accept answer");
    // A hand-written (even corrupt) old record is ignored too (A14).
    fs::write(fx.target_dir().join("accept-answer.json"), "{ not json").unwrap();
    fx.assert_review_waiting("with a corrupt old accept-answer.json present");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
}

#[test]
fn a_requirement_lacking_green_still_fails_report_and_deliver_and_writes_nothing() {
    let fx = Fx::delegated(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        red("R2", "cmd two"),
    ]);
    let r = fx.report();
    assert_eq!(
        code(&r),
        Some(1),
        "report 1 (R2 has no GREEN): {}",
        show(&r)
    );
    assert!(
        !stdout(&r).contains(REVIEW),
        "an unfinished target must not print the review line: {}",
        show(&r)
    );
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_eq!(code(&o), Some(1), "deliver 1: {}", show(&o));
    assert_empty_dir(&od.path, "refused deliver writes nothing");
}

#[test]
fn unreadable_evidence_is_exit_2_for_report_and_deliver_and_writes_nothing() {
    let fx = complete_delegated();
    fs::write(fx.ledger_path(), "{ this is not json").unwrap();
    let r = fx.report();
    assert_eq!(code(&r), Some(2), "report 2: {}", show(&r));
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_eq!(code(&o), Some(2), "deliver 2: {}", show(&o));
    assert_empty_dir(&od.path, "undeterminable deliver writes nothing");
}

#[test]
fn a_dirty_last_green_still_refuses_deliver() {
    let fx = Fx::delegated(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        green("R1", "cmd one").dirty(),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "premise: complete, review line");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_eq!(code(&o), Some(1), "deliver 1: {}", show(&o));
    assert_empty_dir(&od.path, "refused deliver writes nothing");
}

// ------------------------------------------------------------------ forget

#[test]
fn forget_before_deliver_stays_on_the_human_route_even_after_an_old_accept_answer() {
    let fx = complete_delegated();
    fx.accept(); // the old route to a model-run forget: now ignored
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "complete, not delivered, an old 同意する answer on file",
    );
}

#[test]
fn forget_after_deliver_with_the_entry_recorded_is_allowed_and_removes_the_state() {
    let fx = complete_delegated();
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    assert_allowed(
        &bash(&fx, &fx.root, "fde forget"),
        "documents written and the review entry recorded",
    );
    let out = fx.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
    for gone in ["registration.json", "evidence.json", "ratification.json"] {
        assert!(
            !fx.target_dir().join(gone).exists(),
            "{gone} must be removed"
        );
    }
    for n in NAMES {
        assert!(
            od.path.join(n).is_file(),
            "{n} (the preserved evidence) survives forget"
        );
    }
}

#[test]
fn forget_after_a_deliver_whose_entry_could_not_be_recorded_stays_on_the_human_route() {
    let fx = complete_delegated();
    let ow = FakeOverwatch::new(OwMode::NotRecorded);
    let od = out_dir();
    let o = fx.deliver_with(&fx.root, &[], &od.path, &[("PATH", &ow.path_env())]);
    assert_eq!(
        code(&o),
        Some(2),
        "premise: recorded:false refuses deliver: {}",
        show(&o)
    );
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "the entry is not recorded and no document was written",
    );
}
