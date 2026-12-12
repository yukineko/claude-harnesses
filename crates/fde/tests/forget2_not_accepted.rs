// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-forget2: every case that is not a determined 済 keeps the Ask
//! route. Run: `cargo test -p fde --test forget2_not_accepted`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Every case starts from the accepted fixture and asserts that the plain
//! `fde forget` is ALLOWED (the premise: 済 is what flips the verdict, and the
//! same fixture changes exactly one input afterwards), then breaks one input
//! and asserts: exit 2, the deny message names `fde forget --by-ask` and
//! `削除する`, the per-target state is byte-identical after the gate call, and
//! the Ask route (`[fde-forget <state_key>]` + `削除する`, then
//! `fde forget --by-ask`) still removes the registration.
//!
//! On 0.1.106 the premise fails (nothing is ever allowed with evidence), so
//! each test is RED for the one reason R1 targets. Without the premise cases
//! (a)-(h) would already pass: they are the rule that stays.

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
        "premise: 済 allows the plain forget",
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

// (a) evidence present and no acceptance record
#[test]
fn a_no_acceptance_record_denies() {
    let fx = done();
    premise_allowed(&fx);
    fs::remove_file(accept_path(&fx)).unwrap();
    assert!(!report_says_done(&fx), "premise: report no longer says 済");
    denied_then_ask_route(&fx, &fx.root, "fde forget", "(a) no accept-answer.json");
}

// (b) the last answer was not 同意する
#[test]
fn b_last_answer_not_accepting_denies() {
    let fx = done();
    premise_allowed(&fx);
    answer(&fx, "却下", "toolu_F2_B");
    assert!(report_says_pending(&fx), "premise: report says 待ち");
    denied_then_ask_route(&fx, &fx.root, "fde forget", "(b) last answer 却下");
}

// (c) stale: three ways, each makes `fde report` print 待ち
#[test]
fn c_commit_after_the_answer_denies() {
    let fx = done();
    premise_allowed(&fx);
    fs::write(fx.root.join("after.txt"), "x\n").unwrap();
    git(&fx.root, &["add", "after.txt"]);
    git(&fx.root, &["commit", "-q", "-m", "after the answer"]);
    assert!(report_says_pending(&fx), "premise: report says 待ち");
    denied_then_ask_route(&fx, &fx.root, "fde forget", "(c) commit after the answer");
}

#[test]
fn c_uncommitted_change_after_the_answer_denies() {
    let fx = done();
    premise_allowed(&fx);
    fs::write(fx.root.join("dirty.txt"), "x\n").unwrap();
    assert!(!report_says_done(&fx), "premise: report no longer says 済");
    denied_then_ask_route(
        &fx,
        &fx.root,
        "fde forget",
        "(c) changed file after the answer",
    );
}

#[test]
fn c_reratify_after_the_answer_denies() {
    let fx = done();
    premise_allowed(&fx);
    let place = common::TempPlace::new("fde-f2-rat-");
    let v = serde_json::json!({
        "decision": "ratify", "author": "model-author-x", "verifier": "model-verifier-y",
        "rationale": "ratified again after the answer; assumptions reversible",
        "findings": [
          {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED", "resolution": "fixed"},
          {"id": "F2", "claim": "c2", "evidence_quote": "q2", "status": "REFUTED", "refutation_evidence": "e"}
        ]
    });
    let p = place.path.join("verdict.json");
    fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let out = fx.fde(&["ratify", "--delegated", "--verdict", p.to_str().unwrap()]);
    assert_eq!(
        common::code(&out),
        Some(0),
        "fixture: re-ratify: {}",
        common::show(&out)
    );
    assert!(!report_says_done(&fx), "premise: report no longer says 済");
    denied_then_ask_route(
        &fx,
        &fx.root,
        "fde forget",
        "(c) re-ratify after the answer",
    );
}

#[test]
fn c_ledger_change_after_the_answer_denies() {
    let fx = done();
    premise_allowed(&fx);
    append_ledger_record(&fx);
    assert!(report_says_pending(&fx), "premise: report says 待ち");
    denied_then_ask_route(
        &fx,
        &fx.root,
        "fde forget",
        "(c) ledger record after the answer",
    );
}

// (d) acceptance recorded for a different spec fingerprint
#[test]
fn d_acceptance_for_another_spec_fingerprint_denies() {
    let fx = done();
    premise_allowed(&fx);
    edit_json(&accept_path(&fx), |v| {
        v["fingerprint"] = serde_json::json!("0".repeat(64));
    });
    assert!(!report_says_done(&fx), "premise: report no longer says 済");
    denied_then_ask_route(&fx, &fx.root, "fde forget", "(d) other spec fingerprint");
}

// (e) acceptance recorded but a requirement is not RED then GREEN
#[test]
fn e_requirement_without_green_denies_and_green_flips_it() {
    let fx = pending();
    // R2 loses its GREEN (RED only), then the human accepts.
    edit_json(&fx.ledger_path(), |v| {
        let recs = v["records"].as_array_mut().unwrap();
        recs.retain(|r| !(r["req"] == "R2" && r["kind"] == "green"));
    });
    fx.accept();
    assert!(
        !report_says_done(&fx),
        "premise: acceptance is recorded but R2 is not GREEN, no 済 line"
    );
    let before = target_snapshot(&fx);
    assert_denied(&bash(&fx, &fx.root, "fde forget"), "(e) R2 without GREEN");
    assert_eq!(
        before,
        target_snapshot(&fx),
        "denied gate call touches nothing"
    );
    // Same fixture, one input changed: R2 gets its GREEN, the human accepts again.
    fx.append(&[green("R2", "cargo test -p fde --test t_R2")]);
    fx.accept();
    fx.assert_report(0, "R2 GREEN and accepted again");
    premise_allowed(&fx);
}

// (f) a human-ratified target has no final confirmation, even with a planted answer
#[test]
fn f_human_ratified_target_denies_even_with_a_planted_answer() {
    let fx = Fx::human(&std_spec());
    fx.complete();
    // A well-formed answer, by hand, with the right fingerprint and the digests
    // of the files it can see (the code digest cannot be computed here).
    let rec = serde_json::json!({
        "schema": 2, "accepted": true, "fingerprint": fx.spec_fp(),
        "session_id": "s1", "recorded_at": 0,
        "registration": sha_file(&fx.target_dir().join("registration.json")),
        "ratification": sha_file(&fx.target_dir().join("ratification.json")),
        "ledger": sha_file(&fx.ledger_path()),
        "code": "0".repeat(64),
    });
    fs::write(accept_path(&fx), serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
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
fn g_accept_answer_not_json_denies_and_restoring_allows() {
    let saved = std::cell::RefCell::new(Vec::new());
    undetermined_case(
        "(g) accept-answer.json = not json",
        |fx| {
            *saved.borrow_mut() = fs::read(accept_path(fx)).unwrap();
            fs::write(accept_path(fx), "not json").unwrap();
        },
        |fx| fs::write(accept_path(fx), &*saved.borrow()).unwrap(),
    );
}

#[test]
fn g_accept_answer_unknown_schema_denies_and_restoring_allows() {
    let saved = std::cell::RefCell::new(Vec::new());
    undetermined_case(
        "(g) accept-answer.json schema 99",
        |fx| {
            *saved.borrow_mut() = fs::read(accept_path(fx)).unwrap();
            edit_json(&accept_path(fx), |v| v["schema"] = serde_json::json!(99));
        },
        |fx| fs::write(accept_path(fx), &*saved.borrow()).unwrap(),
    );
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
    fx.accept();
    fx.assert_report(0, "accepted");
    let cmd = format!("fde forget {}", fx.root.display());
    assert_allowed(
        &bash(&fx, &o.root, &cmd),
        "premise: 済 from the registering project",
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
    fx.accept();
    let root_str = fx.root.to_str().unwrap().to_string();
    let moved = fx.root.with_file_name("wt-moved-away");
    fs::rename(&fx.root, &moved).unwrap();
    // premise of the whole file: the accepted fixture allows (checked on the
    // intact tree in the sibling test); here only the Ask route is observed.
    fs::rename(&moved, &fx.root).unwrap();
    assert_allowed(
        &bash(&fx, &o.root, &format!("fde forget {root_str}")),
        "premise: 済 allows from the registering project",
    );
    fs::rename(&fx.root, &moved).unwrap();
    ask_route_removes(&fx, &o.root, Some(&root_str));
    fs::rename(&moved, &fx.root).unwrap();
}

// (h) another project: 済 determined true but cwd outside registered_from and the target
#[test]
fn h_another_project_denies_even_when_accepted() {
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
fn by_ask_from_the_same_project_still_works_on_an_accepted_registration() {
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
