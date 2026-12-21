#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §3/§5 liveness: an untestable want is never
//! promoted, so `want done` (queued only) can never close it and the fde
//! stop-gate traps the driver. Decision (D, reversible): `want done ID
//! --decision-record REF` closes a `specified` want that has `untestable`
//! set, recording REF on the want. Everything else stays refused.

mod want_support;
use want_support::*;

fn store(fx: &Fx) -> Vec<u8> {
    std::fs::read(wants_path(&fx.linked)).unwrap()
}

fn untestable_specified(fx: &Fx, title: &str) -> String {
    let id = captured_want(fx, title);
    let (c, o, e) = want(
        fx,
        &fx.linked,
        &["specify", &id, "--untestable", "cannot be measured"],
    );
    assert_eq!(c, 0, "control specify --untestable: {o:?} {e:?}");
    assert_eq!(want_status(fx, &id), "specified", "control");
    id
}

#[test]
fn untestable_specified_closes_with_decision_record_and_ref_is_stored() {
    let fx = fixture();
    let id = untestable_specified(&fx, "doc wording");
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["done", &id, "--decision-record", "D-zzrefmarker-42"],
    );
    assert_eq!(c, 0, "done with decision record: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "done");
    let text = String::from_utf8(store(&fx)).unwrap();
    assert!(text.contains("D-zzrefmarker-42"), "ref not stored: {text}");
}

#[test]
fn untestable_specified_without_decision_record_is_refused() {
    let fx = fixture();
    let id = untestable_specified(&fx, "doc wording");
    // positive control: the same want does close WITH the flag (on a copy).
    let saved = store(&fx);
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["done", &id, "--decision-record", "D-ctl"],
    );
    assert_eq!(c, 0, "positive control: {o:?} {e:?}");
    std::fs::write(wants_path(&fx.linked), &saved).unwrap();

    let (c, o, e) = want(&fx, &fx.linked, &["done", &id]);
    assert_eq!(c, 2, "must refuse without a record: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(store(&fx), saved, "nothing may be written");
    assert_eq!(want_status(&fx, &id), "specified");
}

#[test]
fn specified_with_criteria_is_not_closable_by_decision_record() {
    let fx = fixture();
    let id = captured_want(&fx, "testable thing");
    let crit = fx.linked.join("criteria.md");
    std::fs::write(&crit, "observable via zzcrit\n").unwrap();
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["specify", &id, "--criteria", crit.to_str().unwrap()],
    );
    assert_eq!(c, 0, "control specify --criteria: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "specified", "control");
    let before = store(&fx);

    let (c, o, e) = want(&fx, &fx.linked, &["done", &id, "--decision-record", "D-1"]);
    assert_eq!(c, 2, "criteria want must not close: {o:?} {e:?}");
    assert!(
        !e.contains("unexpected argument"),
        "must be a real refusal: {e:?}"
    );
    assert_eq!(store(&fx), before, "nothing may be written");
    assert_eq!(want_status(&fx, &id), "specified");
}

#[test]
fn captured_is_not_closable_by_decision_record() {
    let fx = fixture();
    let id = captured_want(&fx, "just captured");
    let before = store(&fx);
    let (c, o, e) = want(&fx, &fx.linked, &["done", &id, "--decision-record", "D-1"]);
    assert_eq!(c, 2, "captured must not close: {o:?} {e:?}");
    assert!(
        !e.contains("unexpected argument"),
        "must be a real refusal: {e:?}"
    );
    assert_eq!(store(&fx), before, "nothing may be written");
    assert_eq!(want_status(&fx, &id), "captured");
}

#[test]
fn control_queued_want_done_needs_no_flag() {
    let fx = fixture();
    let id = ready_want(&fx, "queued control");
    let (c, o, e) = want(&fx, &fx.linked, &["promote", &id]);
    assert_eq!(c, 0, "control promote: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "queued");
    let (c, o, e) = want(&fx, &fx.linked, &["done", &id]);
    assert_eq!(c, 0, "queued done: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "done");
}
