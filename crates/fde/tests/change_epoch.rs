// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-change: the epoch and HEAD rules (invariant 6) still hold
//! for carried-over records. A RED is carried only when its recorded head H
//! satisfies R_old <= H <= R_new (ancestor-or-equal on the commit graph), is
//! still checked by the history rule against its own R_old, keeps its
//! dirtiness, and the GREEN that completes it is a current-epoch record.
//! Re-ratifying the SAME bytes at another HEAD still discards everything
//! (ruling 2026-11-04, kept). Run: `cargo test -p fde --test change_epoch`.
//!
//! Plain `fde ratify` only (the three-path matrix is R2/R3's). Real git
//! commits and `git reset --hard` in a temp target.
//!
//! Controls (pass before the implementation): same bytes at a descendant
//! commit discards everything, with the `ignored:` line. The rest fails now
//! because nothing is carried.
//!
//! Not tested: R_old/H relations that need a record head git cannot resolve
//! (the history rule's own tests in reratify_epoch.rs cover those).

mod change_support;
mod common;
mod deliver_support;

use std::fs;

use change_support::*;
use common::{code, show, stdout};

const IDS: [&str; 4] = ["R1", "R2", "R3", "R4"];

fn edited(spec: &Spec) -> Spec {
    spec.clone().set_statement("R1", "firsT")
}

#[test]
fn same_bytes_at_a_descendant_commit_discard_everything() {
    // Control (passes today): the 2026-11-04 behaviour is kept.
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    ch.commit("c1");
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(nothing_reported(&stdout(&out)), "{:?}", stdout(&out));
    let r = ch.report();
    assert!(
        stdout(&r).contains("ignored: 4 record(s) from an earlier ratification"),
        "{}",
        show(&r)
    );
    let v = ch.verify();
    assert!(
        names_unmeasured(&v, "R1") && names_unmeasured(&v, "R2"),
        "{}",
        show(&v)
    );
}

#[test]
fn changed_bytes_at_a_descendant_commit_keep_the_red_but_not_the_green() {
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    ch.commit("c1");
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let v = ch.verify();
    assert!(
        names_unresolved(&v, "R2"),
        "R2 keeps its RED, not its GREEN: {}",
        show(&v)
    );
    assert!(names_unmeasured(&v, "R1"), "R1 was edited: {}", show(&v));
    let r = ch.report();
    assert!(
        stdout(&r).contains("ignored: 3 record(s) from an earlier ratification"),
        "the old GREEN of R2 and both records of R1 are ignored: {}",
        show(&r)
    );
    // A new GREEN with the same CMD, recorded at the new HEAD, completes it.
    // test-weakening-justified: seeded GREEN (no `fde evidence` inside the
    // sandbox); the old "exits 0" was an observation of that command and is
    // untestable here, the head/kind assertions below are unchanged.
    ch.seed("green", "R2", &ch.cmd("R2-a"));
    let l = ch.ledger();
    let last = l["records"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        last["head"].as_str().unwrap(),
        ch.head(),
        "the GREEN is at the current code"
    );
    assert_eq!(last["kind"], "green");
}

#[test]
fn a_red_recorded_after_r_old_and_before_r_new_is_carried() {
    // R_old = C0, H = C1 (RED/GREEN recorded after a commit), R_new = C2.
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    ch.commit("c1");
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    ch.commit("c2");
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let m = classify(&stdout(&out), &IDS);
    assert_eq!(
        m.get("R2"),
        Some(&Class::Carried),
        "{m:?} in {:?}",
        stdout(&out)
    );
    let v = ch.verify();
    assert!(names_unresolved(&v, "R2"), "{}", show(&v));
}

#[test]
fn a_reset_to_a_commit_before_the_reds_head_carries_nothing() {
    // R_old = C0; RED/GREEN at C1; reset --hard C0; re-ratify at C0: H (C1)
    // is not an ancestor of R_new (C0).
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    let c0 = ch.head();
    ch.commit("c1");
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    ch.reset_hard(&c0);
    assert_eq!(ch.head(), c0, "premise: HEAD is back at C0");
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let m = classify(&stdout(&out), &IDS);
    assert!(
        m.contains_key("R2") && m.get("R2") != Some(&Class::Carried),
        "R2 must be classified and not carried: {m:?} in {:?}",
        stdout(&out)
    );
    let v = ch.verify();
    assert!(
        names_unmeasured(&v, "R2"),
        "R2's RED is not carried: {}",
        show(&v)
    );
}

#[test]
fn a_sibling_branch_where_r_old_is_not_an_ancestor_carries_nothing() {
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    let c0 = ch.head();
    ch.commit("c1");
    let again = ch.ratify(); // same bytes: R_old becomes C1
    assert_eq!(code(&again), Some(0), "{}", show(&again));
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    ch.reset_hard(&c0);
    let c2 = ch.commit("c2-sibling");
    assert_ne!(
        c2,
        ch.ratification()["head"].as_str().unwrap(),
        "premise: a sibling of R_old"
    );
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let m = classify(&stdout(&out), &IDS);
    assert!(
        m.contains_key("R2") && m.get("R2") != Some(&Class::Carried),
        "{m:?} in {:?}",
        stdout(&out)
    );
    let v = ch.verify();
    assert!(names_unmeasured(&v, "R2"), "{}", show(&v));
}

#[test]
fn a_carried_red_that_leaves_the_ratified_history_makes_verify_and_report_exit_2() {
    // R_old = C1 (so C0 lies before it). RED/GREEN at C1, carry at C2.
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    let c0 = ch.head();
    ch.commit("c1");
    let again = ch.ratify();
    assert_eq!(code(&again), Some(0), "{}", show(&again));
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    ch.commit("c2");
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    ch.done("R1", "R1-b");
    ch.seed("green", "R2", &ch.cmd("R2-a"));
    // Control: the unedited carried RED at a descendant HEAD is accepted.
    let v = ch.verify();
    assert_eq!(
        code(&v),
        Some(0),
        "control: verify accepts the carried RED: {}",
        show(&v)
    );
    let r = ch.report();
    assert_eq!(
        code(&r),
        Some(0),
        "control: report accepts it: {}",
        show(&r)
    );
    // Edit the carried RED's head to a commit before R_old.
    let mut l = ch.ledger();
    let pos = ch.positions("R2", "red")[0] - 1;
    l["records"][pos]["head"] = serde_json::json!(c0);
    ch.write_ledger(&l);
    let v2 = ch.verify();
    assert_eq!(
        code(&v2),
        Some(2),
        "verify: off the ratified history: {}",
        show(&v2)
    );
    let r2 = ch.report();
    assert_eq!(
        code(&r2),
        Some(2),
        "report: off the ratified history: {}",
        show(&r2)
    );
}

#[test]
fn a_dirty_carried_red_keeps_its_dirty_marking_in_the_report() {
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    fs::write(ch.root.join("untracked-change.txt"), "dirty\n").unwrap();
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let l = ch.ledger();
    let pos = ch.positions("R2", "red")[0] - 1;
    assert_eq!(
        l["records"][pos]["dirty"], true,
        "premise: the RED was recorded on a dirty tree"
    );
    let before = ch.report();
    let line_before = stdout(&before)
        .lines()
        .find(|l| l.trim_start().starts_with("R2:"))
        .unwrap_or("")
        .to_string();
    assert!(
        line_before.contains("dirty"),
        "premise: report marks it dirty: {line_before:?}"
    );
    fs::remove_file(ch.root.join("untracked-change.txt")).unwrap();
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let after = ch.report();
    let s = stdout(&after);
    let marked = s
        .lines()
        .filter(|l| l.contains("R2") && l.contains("carried"))
        .any(|l| l.contains("dirty"));
    assert!(
        marked,
        "the carried RED of R2 must show the same dirty marking: {s}"
    );
}
