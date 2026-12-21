#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §3/§4: `want drop ID --reason R` (reason required).
//! SPEC GAP: whether dropped/done wants are hidden from default `want list`
//! is unspecified, so only the status text is asserted.

mod want_support;
use want_support::*;

#[test]
fn drop_with_reason_sets_dropped_and_records_reason() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx, &fx.linked, "no longer wanted");
    assert_eq!(c, 0, "control add: {o:?} {e:?}");
    let id = want_id(&fx, "no longer wanted");
    assert_eq!(want_status(&fx, &id), "captured", "control");

    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["drop", &id, "--reason", "zzdropreason obsolete"],
    );
    assert_eq!(c, 0, "drop with reason: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "dropped");
    let store = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    assert!(store.contains("zzdropreason"), "reason recorded: {store}");
}

#[test]
fn drop_without_reason_exits_2_and_changes_nothing() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx, &fx.linked, "keep me");
    assert_eq!(c, 0, "control add: {o:?} {e:?}");
    let id = want_id(&fx, "keep me");
    // positive control: the same subcommand with a reason is accepted
    // (distinguishes a missing-reason refusal from an unknown subcommand).
    let (c, o, e) = want(&fx, &fx.linked, &["drop", &id, "--reason", "ctl"]);
    assert_eq!(c, 0, "control: drop with reason: {o:?} {e:?}");

    let fx2 = fixture();
    let (c, _, _) = want_add(&fx2, &fx2.linked, "keep me");
    assert_eq!(c, 0);
    let id2 = want_id(&fx2, "keep me");
    let before = std::fs::read(wants_path(&fx2.linked)).unwrap();
    let (c, o, e) = want(&fx2, &fx2.linked, &["drop", &id2]);
    assert_eq!(c, 2, "missing --reason must exit 2: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(std::fs::read(wants_path(&fx2.linked)).unwrap(), before);
    assert_eq!(want_status(&fx2, &id2), "captured");
}

#[test]
fn drop_unknown_id_exits_2() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx, &fx.linked, "real");
    assert_eq!(c, 0, "{o:?} {e:?}");
    let id = want_id(&fx, "real");
    let (c, o, e) = want(&fx, &fx.linked, &["drop", "no-such-id", "--reason", "r"]);
    assert_eq!(c, 2, "unknown id: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "captured");
    let (c, _, _) = want(&fx, &fx.linked, &["drop", &id, "--reason", "r"]);
    assert_eq!(c, 0, "control: real id drops");
}
