// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t9 R3: `intake done` records a compass outcome for a `compass` tag:
//! `compass suggest-verdict --tests-delta <N> --regressions 0`, then
//! `compass outcome --verdict <suggested> --evidence <summary>`, run in the
//! directory backlog ran in (intake.json `backlog_dir`).
//!
//! "backlog done was done" in stderr is asserted loosely: stderr must contain
//! the text `backlog done` (it would also match a refusal message).

mod common;
mod stage3_p8_support;
mod t9b_support;

use common::{code, show, stderr};
use t9b_support::*;

const R2: &[(&str, &str)] = &[("R1", "first"), ("R2", "second")];

fn compass_fake() -> Fake {
    let c = Fake::new("compass");
    // `unchanged` (not the likely `forward`) proves the verdict is passed through.
    c.script("suggest-verdict", "{\"suggested\":\"unchanged\"}\n", "", 0);
    c
}

fn value_after(argv: &[String], flag: &str) -> String {
    let i = argv
        .iter()
        .position(|a| a == flag)
        .unwrap_or_else(|| panic!("{flag} in {argv:?}"));
    argv[i + 1].clone()
}

#[test]
fn compass_tag_runs_suggest_verdict_then_outcome_with_evidence() {
    let (e, s, cmds) = complete(R2, &["compass"]);
    add_charter(&e);
    let c = compass_fake();
    let out = done(&e, &s, &[&c]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));

    let sv = c.calls_of("suggest-verdict");
    assert_eq!(sv.len(), 1, "{:?}", c.calls());
    assert_eq!(value_after(&sv[0], "--tests-delta"), "2", "{:?}", sv[0]);
    assert_eq!(value_after(&sv[0], "--regressions"), "0", "{:?}", sv[0]);

    let oc = c.calls_of("outcome");
    assert_eq!(oc.len(), 1, "{:?}", c.calls());
    assert_eq!(value_after(&oc[0], "--verdict"), "unchanged", "{:?}", oc[0]);
    let ev = value_after(&oc[0], "--evidence");
    for needle in [RUN_ID, "R1", "R2", cmds[0].as_str(), cmds[1].as_str()] {
        assert!(ev.contains(needle), "evidence lacks {needle:?}: {ev}");
    }

    let want = e.root().canonicalize().unwrap();
    assert_eq!(c.cwd_of("suggest-verdict"), want, "suggest-verdict cwd");
    assert_eq!(c.cwd_of("outcome"), want, "outcome cwd");
    assert_eq!(s.calls_of("done").len(), 1, "{:?}", s.calls());
}

/// Guard: passes before the change.
#[test]
fn no_compass_tag_does_not_call_compass() {
    let (e, s, _) = complete(R2, &["scout"]);
    add_charter(&e);
    let c = compass_fake();
    let out = done(&e, &s, &[&c]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(c.calls_of("suggest-verdict").is_empty(), "{:?}", c.calls());
    assert!(c.calls_of("outcome").is_empty(), "{:?}", c.calls());
}

fn failure_case(c: &Fake, what: &str) -> (std::process::Output, Vec<Vec<String>>) {
    let (e, s, _) = complete(R2, &["compass"]);
    add_charter(&e);
    let out = done(&e, &s, &[c]);
    assert_exit2(&out, what);
    assert!(
        stderr(&out).contains("backlog done"),
        "{what}: {}",
        show(&out)
    );
    assert_eq!(
        s.calls_of("done").len(),
        1,
        "{what}: backlog done came first"
    );
    (out, c.calls())
}

#[test]
fn suggest_verdict_exit_1_is_exit_2() {
    let c = compass_fake();
    c.script("suggest-verdict", "", "boom\n", 1);
    let (_out, calls) = failure_case(&c, "suggest-verdict exit 1");
    assert!(
        calls.iter().all(|a| a[0] != "outcome"),
        "no outcome after a failed suggest-verdict: {calls:?}"
    );
}

#[test]
fn outcome_exit_1_is_exit_2_with_manual_outcome_command() {
    let c = compass_fake();
    c.script("outcome", "", "outcome refused\n", 1);
    let (out, _) = failure_case(&c, "outcome exit 1");
    let err = stderr(&out);
    assert!(
        err.contains("compass outcome --verdict"),
        "manual command: {err}"
    );
    assert!(err.contains("--evidence"), "manual command: {err}");
}

#[test]
fn unreadable_suggested_value_is_exit_2() {
    let c = compass_fake();
    c.script("suggest-verdict", "{\"suggested\":\"maybe\"}\n", "", 0);
    let (_out, calls) = failure_case(&c, "suggested=maybe");
    assert!(
        calls.iter().all(|a| a[0] != "outcome"),
        "outcome must not be recorded for an unreadable verdict: {calls:?}"
    );
}

#[test]
fn hyp_and_compass_tags_do_both() {
    let (e, s, _) = complete(R2, &["hyp:abc", "compass"]);
    add_charter(&e);
    let c = compass_fake();
    let h = Fake::new("hypothesis");
    let out = done(&e, &s, &[&c, &h]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(h.calls_of("await-measurement").len(), 1, "{:?}", h.calls());
    assert_eq!(c.calls_of("outcome").len(), 1, "{:?}", c.calls());
}

#[test]
fn compass_not_found_is_exit_2_and_backlog_done_not_called() {
    let (e, s, _) = complete(R2, &["compass"]);
    add_charter(&e);
    let out = done(&e, &s, &[]);
    assert_exit2(&out, "compass not found");
    assert!(s.calls_of("done").is_empty(), "{:?}", s.calls());
}

#[test]
fn missing_charter_is_exit_2_and_backlog_done_not_called() {
    let (e, s, _) = complete(R2, &["compass"]);
    // no .compass/charter.md in the directory backlog ran in
    let c = compass_fake();
    let out = done(&e, &s, &[&c]);
    assert_exit2(&out, "no charter");
    assert!(s.calls_of("done").is_empty(), "{:?}", s.calls());
    assert!(c.calls_of("outcome").is_empty(), "{:?}", c.calls());
}
