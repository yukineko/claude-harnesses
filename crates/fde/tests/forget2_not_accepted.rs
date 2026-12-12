// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-forget2, RE-ANCHORED by fde-delegate-all R7/R10: every case
//! that is not "delivered with the review entry recorded" keeps the Ask route.
//! (Before: "every case that is not a determined 済".) Run:
//! `cargo test -p fde --features test-grant-dir --test forget2_not_accepted`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Every case starts from the delivered fixture and asserts that the plain
//! `fde forget` is ALLOWED (the premise: deliver is what flips the verdict, and
//! the same fixture changes exactly one input afterwards), then breaks one
//! input and asserts: exit 2, the deny message names `fde forget --by-ask` and
//! `削除する`, the per-target state is byte-identical after the gate call, and
//! the Ask route (`[fde-forget <state_key>]` + `削除する`, then
//! `fde forget --by-ask`) still removes the registration.
//!
//! Re-anchoring record (R10), what each old test became:
//! - (a) `a_no_acceptance_record_denies` -> `a_not_delivered_denies` and
//!   `a2_deliver_refused_for_the_entry_denies` (the two necessary conditions).
//! - (b) `b_last_answer_not_accepting_denies` and (d)
//!   `d_acceptance_for_another_spec_fingerprint_denies` -> `b_old_answers_are_ignored`
//!   (an old answer never allows and never denies).
//! - (c) commit / uncommitted change / re-ratify / ledger change after the
//!   answer denied because the answer was bound to a code digest. That
//!   binding is abolished and R7 states no new rule for those four inputs, so
//!   they become `c_changes_after_deliver_never_bring_back_a_retired_line`,
//!   which pins only what R7 does state (report never prints 最終確認).
//! - (e) `e_requirement_without_green_denies_and_green_flips_it`: deliver is
//!   what is refused for a requirement without GREEN; same property.
//! - (f) the planted accept answer is gone with the accept path; the human
//!   target stays on the human route even when delivered.
//! - (g) the two `accept-answer.json` undetermined cases became "a corrupt old
//!   answer is ignored" (still allowed); the other (g) and (h) are unchanged
//!   apart from the fixture.

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;

use common::{git, run_fde, TempRepo};
use deliver_support::*;
use forget2_support::*;

fn premise_allowed(fx: &Fx) {
    assert_allowed(
        &bash(fx, &fx.root, "fde forget"),
        "premise: delivered (documents written, entry recorded) allows the plain forget",
    );
}

/// Deny from `cwd` with the Ask-route message, state untouched, then the Ask route removes.
fn denied_then_ask_route(fx: &Fx, cwd: &std::path::Path, cmd: &str, what: &str) {
    let before = target_snapshot(fx);
    assert_denied(&bash(fx, cwd, cmd), what);
    assert_eq!(
        before,
        target_snapshot(fx),
        "{what}: a denied gate call leaves the state untouched"
    );
    ask_route_removes(fx, cwd, None);
}

// (a) evidence present, complete, but `fde deliver` has not written the documents
#[test]
fn a_not_delivered_denies() {
    let fx = pending();
    assert!(report_says_done(&fx), "premise: complete, the review line");
    let before = target_snapshot(&fx);
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "(a) complete, not delivered",
    );
    assert_eq!(
        before,
        target_snapshot(&fx),
        "denied gate call touches nothing"
    );
    // Same fixture, one input changed: deliver runs.
    deliver_it(&fx);
    premise_allowed(&fx);
    ask_route_removes(&fx, &fx.root, None);
}

// (a2) deliver ran but the review entry could not be recorded: deliver is
// refused (R8), nothing is written, the plain forget stays denied.
#[test]
fn a2_deliver_refused_for_the_entry_denies() {
    let fx = pending();
    let ow = FakeOverwatch::new(OwMode::NotRecorded);
    let od = out_dir();
    let o = fx.deliver_with(&fx.root, &[], &od.path, &[("PATH", &ow.path_env())]);
    assert_eq!(
        common::code(&o),
        Some(2),
        "premise: recorded:false refuses deliver: {}",
        common::show(&o)
    );
    denied_then_ask_route(&fx, &fx.root, "fde forget", "(a2) entry not recorded");
}

// (b) an old answer, whatever it says, neither allows nor denies
#[test]
fn b_old_answers_are_ignored() {
    // 却下 after delivery: still allowed.
    let fx = done();
    premise_allowed(&fx);
    answer(&fx, "却下", "toolu_F2_B");
    premise_allowed(&fx);
    // 同意する (and a planted record) without delivery: still denied.
    let fx = pending();
    fx.accept();
    let rec = serde_json::json!({
        "schema": 2, "accepted": true, "fingerprint": fx.spec_fp(),
        "session_id": "s1", "recorded_at": 0,
    });
    fs::write(accept_path(&fx), serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
    denied_then_ask_route(
        &fx,
        &fx.root,
        "fde forget",
        "(b) old answers, not delivered",
    );
}

// (c) what used to void the answer no longer exists as a notion
#[test]
fn c_changes_after_deliver_never_bring_back_a_retired_line() {
    let fx = done();
    premise_allowed(&fx);
    fs::write(fx.root.join("after.txt"), "x\n").unwrap();
    git(&fx.root, &["add", "after.txt"]);
    git(&fx.root, &["commit", "-q", "-m", "after deliver"]);
    assert!(!report_prints_retired_line(&fx), "after a commit");
    fs::write(fx.root.join("dirty.txt"), "x\n").unwrap();
    assert!(
        !report_prints_retired_line(&fx),
        "after an uncommitted file"
    );
    assert!(report_says_done(&fx), "the report is still complete");
}

// (e) a requirement is not RED then GREEN: deliver is refused, so forget stays denied
#[test]
fn e_requirement_without_green_denies_and_green_flips_it() {
    let fx = pending();
    // R2 loses its GREEN (RED only).
    edit_json(&fx.ledger_path(), |v| {
        let recs = v["records"].as_array_mut().unwrap();
        recs.retain(|r| !(r["req"] == "R2" && r["kind"] == "green"));
    });
    assert!(
        !report_says_done(&fx),
        "premise: R2 is not GREEN, no review line"
    );
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_eq!(
        common::code(&o),
        Some(1),
        "premise: deliver refused: {}",
        common::show(&o)
    );
    let before = target_snapshot(&fx);
    assert_denied(&bash(&fx, &fx.root, "fde forget"), "(e) R2 without GREEN");
    assert_eq!(
        before,
        target_snapshot(&fx),
        "denied gate call touches nothing"
    );
    // Same fixture, one input changed: R2 gets its GREEN, deliver runs.
    fx.append(&[green("R2", "cargo test -p fde --test t_R2")]);
    deliver_it(&fx);
    fx.assert_report(0, "R2 GREEN and delivered");
    premise_allowed(&fx);
}

// (f) a human-ratified target stays on the human route, even when delivered
#[test]
fn f_human_ratified_target_denies_even_when_delivered() {
    let fx = Fx::human(&std_spec());
    fx.complete();
    deliver_it(&fx);
    let r = fx.report();
    assert!(
        !common::stdout(&r).contains("最終確認"),
        "a human-ratified target prints no 最終確認 line: {}",
        common::show(&r)
    );
    denied_then_ask_route(&fx, &fx.root, "fde forget", "(f) human-ratified target");
}

// (g) undetermined inputs deny; restoring the input allows (same fixture)
fn undetermined_case(what: &str, break_it: impl Fn(&Fx), restore: impl Fn(&Fx)) {
    let fx = done();
    premise_allowed(&fx);
    break_it(&fx);
    let before = target_snapshot(&fx);
    assert_denied(&bash(&fx, &fx.root, "fde forget"), what);
    assert_eq!(before, target_snapshot(&fx), "{what}: state untouched");
    restore(&fx);
    assert_allowed(
        &bash(&fx, &fx.root, "fde forget"),
        &format!("{what}: control, input restored"),
    );
    // The Ask route works with the input broken again.
    break_it(&fx);
    ask_route_removes(&fx, &fx.root, None);
}

#[test]
fn g_a_corrupt_old_accept_answer_is_ignored_and_still_allows() {
    // Re-anchored (was `g_accept_answer_not_json_denies_and_restoring_allows`
    // and `..._unknown_schema_...`): accept-answer.json is not read any more.
    let fx = done();
    premise_allowed(&fx);
    fs::write(accept_path(&fx), "not json").unwrap();
    premise_allowed(&fx);
    fs::write(accept_path(&fx), "{\"schema\":99}").unwrap();
    premise_allowed(&fx);
}

#[test]
fn g_ledger_not_json_denies_and_restoring_allows() {
    let saved = std::cell::RefCell::new(Vec::new());
    undetermined_case(
        "(g) evidence.json = not json",
        |fx| {
            *saved.borrow_mut() = fs::read(fx.ledger_path()).unwrap();
            fs::write(fx.ledger_path(), "not json").unwrap();
        },
        |fx| fs::write(fx.ledger_path(), &*saved.borrow()).unwrap(),
    );
}

#[test]
fn g_env_runs_not_json_denies_and_removing_it_allows() {
    undetermined_case(
        "(g) env-runs.json = not json",
        |fx| fs::write(fx.target_dir().join("env-runs.json"), "not json").unwrap(),
        |fx| fs::remove_file(fx.target_dir().join("env-runs.json")).unwrap(),
    );
}

#[test]
fn g_registration_unreadable_denies() {
    let fx = done();
    premise_allowed(&fx);
    fs::write(fx.target_dir().join("registration.json"), "not json").unwrap();
    assert_denied_plain(
        &bash(&fx, &fx.root, "fde forget"),
        "(g) registration.json = not json",
    );
}

#[test]
fn g_target_root_gone_denies_and_renaming_back_allows() {
    // Registering project = another repo O (so the call has a live cwd).
    let o = TempRepo::new();
    let fx = pending();
    set_registered_from(&fx, &o.root);
    deliver_it(&fx);
    fx.assert_report(0, "delivered");
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(
        &bash(&fx, &o.root, &cmd),
        "premise: delivered, from the registering project",
    );
    let moved = fx.root.with_file_name("wt-moved-away");
    fs::rename(&fx.root, &moved).unwrap();
    assert_denied(&bash(&fx, &o.root, &cmd), "(g) target root renamed away");
    fs::rename(&moved, &fx.root).unwrap();
    assert_allowed(
        &bash(&fx, &o.root, &cmd),
        "(g) control: renamed back, tree and HEAD the same",
    );
}

#[test]
fn g_target_root_gone_ask_route_still_forgets() {
    let o = TempRepo::new();
    let fx = pending();
    set_registered_from(&fx, &o.root);
    deliver_it(&fx);
    let root_str = fx.root.to_str().unwrap().to_string();
    let moved = fx.root.with_file_name("wt-moved-away");
    // premise of the whole file: the delivered fixture allows (checked on the
    // intact tree); here only the Ask route is observed with the root gone.
    assert_allowed(
        &bash(&fx, &o.root, &format!("fde forget {root_str}")),
        "premise: delivered allows from the registering project",
    );
    fs::rename(&fx.root, &moved).unwrap();
    ask_route_removes(&fx, &o.root, Some(&root_str));
    fs::rename(&moved, &fx.root).unwrap();
}

// (h)
#[test]
fn h_another_project_denies_even_when_delivered() {
    let fx = done();
    premise_allowed(&fx);
    let p = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    let before = target_snapshot(&fx);
    assert_denied(&bash(&fx, &p.root, &cmd), "(h) second repo as cwd");
    assert_eq!(before, target_snapshot(&fx), "state untouched");
    // `--by-ask` from the other project still works with a recorded approval.
    ask_route_removes(&fx, &p.root, Some(fx.root.to_str().unwrap()));
}

#[test]
fn by_ask_from_the_same_project_still_works_on_a_delivered_registration() {
    let fx = done();
    premise_allowed(&fx);
    let out = run_fde(&fx.root, &fx.state, &["forget", "--by-ask"]);
    assert_eq!(
        common::code(&out),
        Some(1),
        "no approval recorded: exit 1, nothing removed: {}",
        common::show(&out)
    );
    assert!(registration_exists(&fx));
    ask_route_removes(&fx, &fx.root, None);
}
