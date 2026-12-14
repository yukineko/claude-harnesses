// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t9 R2: `intake done` writes back `hyp:<ID>` tags to hypothesis
//! (`hypothesis await-measurement <ID> --run <RUN>`, RUN = spec id) after
//! `backlog done`. Black-box CLI tests with fake `backlog` / `hypothesis`.
//!
//! Not covered here (another author): the real `hypothesis await-measurement`
//! refusing validated / rejected hypotheses.
//!
//! "backlog done was done" in stderr is asserted loosely: stderr must contain
//! the text `backlog done`. That does not prove the sentence says it is already
//! done (it would also match a refusal message); exact wording is the
//! implementer's.

mod common;
mod stage3_p8_support;
mod t9b_support;

use common::{code, show, stderr};
use t9b_support::*;

const R: &[(&str, &str)] = &[("R1", "first")];

fn hyp_fake() -> Fake {
    Fake::new("hypothesis")
}

#[test]
fn hyp_tag_calls_await_measurement_exactly_once_and_exits_0() {
    let (e, s, _) = complete(R, &["hyp:abc123"]);
    let h = hyp_fake();
    let out = done(&e, &s, &[&h]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let aw = h.calls_of("await-measurement");
    assert_eq!(aw.len(), 1, "exactly once: {:?}", h.calls());
    assert_eq!(
        aw[0],
        vec!["await-measurement", "abc123", "--run", RUN_ID],
        "argv"
    );
    assert!(h.calls_of("validate").is_empty(), "{:?}", h.calls());
    assert!(h.calls_of("reject").is_empty(), "{:?}", h.calls());
    assert_eq!(
        s.calls_of("done").len(),
        1,
        "backlog done once: {:?}",
        s.calls()
    );
}

#[test]
fn two_hyp_tags_call_once_each() {
    let (e, s, _) = complete(R, &["hyp:abc123", "hyp:def456"]);
    let h = hyp_fake();
    let out = done(&e, &s, &[&h]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let mut ids: Vec<String> = h
        .calls_of("await-measurement")
        .iter()
        .map(|c| c[1].clone())
        .collect();
    ids.sort();
    assert_eq!(ids, vec!["abc123", "def456"], "{:?}", h.calls());
}

#[test]
fn hypothesis_found_in_plugin_cache_when_not_on_path() {
    let (e, s, _) = complete(R, &["hyp:abc123"]);
    let h = hyp_fake();
    plant_in_cache(s.home.path(), &h, "0.1.0");
    let path = format!("{}:/usr/bin:/bin", s.dir.display());
    let out = done_with_path(&e, &s, &path);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(h.calls_of("await-measurement").len(), 1, "{:?}", h.calls());
}

/// Guard: passes before the change (nothing is written back for report != 0).
#[test]
fn report_not_zero_calls_neither_hypothesis_nor_backlog_done() {
    let (e, s) = intaken_with_claim(R, &claim_json(&tags_fragment(&["hyp:abc123"])));
    red_only(&e, "R1");
    let h = hyp_fake();
    let out = done(&e, &s, &[&h]);
    assert_ne!(code(&out), Some(0), "{}", show(&out));
    assert!(
        h.calls_of("await-measurement").is_empty(),
        "{:?}",
        h.calls()
    );
    assert!(s.calls_of("done").is_empty(), "{:?}", s.calls());
}

/// Guard: passes before the change.
#[test]
fn no_hyp_tag_does_not_call_hypothesis() {
    let (e, s, _) = complete(R, &["scout"]);
    let h = hyp_fake();
    let out = done(&e, &s, &[&h]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(
        h.calls_of("await-measurement").is_empty(),
        "{:?}",
        h.calls()
    );
}

#[test]
fn hypothesis_exit_1_is_exit_2_with_output_done_note_and_manual_command() {
    let (e, s, _) = complete(R, &["hyp:abc123"]);
    let h = hyp_fake();
    h.script(
        "await-measurement",
        "HYP-SAYS-NO-XYZZY\n",
        "HYP-SAYS-NO-XYZZY\n",
        1,
    );
    let out = done(&e, &s, &[&h]);
    assert_exit2(&out, "hypothesis exit 1");
    let err = stderr(&out);
    assert!(
        err.contains("HYP-SAYS-NO-XYZZY"),
        "hypothesis output: {err}"
    );
    assert!(err.contains("backlog done"), "backlog done note: {err}");
    assert!(
        err.contains(&format!(
            "hypothesis await-measurement abc123 --run {RUN_ID}"
        )),
        "manual command: {err}"
    );
    assert_eq!(s.calls_of("done").len(), 1, "backlog done happened first");
}

#[test]
fn hypothesis_not_found_is_exit_2_and_backlog_done_not_called() {
    let (e, s, _) = complete(R, &["hyp:abc123"]);
    let out = done(&e, &s, &[]);
    assert_exit2(&out, "hypothesis not found");
    assert!(s.calls_of("done").is_empty(), "{:?}", s.calls());
}

#[test]
fn tags_undetermined_is_exit_2_and_backlog_done_not_called() {
    // claim output without a `tags` array -> intake.json `tags_undetermined`
    let (e, s) = intaken_with_claim(R, &claim_json(""));
    red_then_green(&e, "R1");
    let h = hyp_fake();
    let out = done(&e, &s, &[&h]);
    assert_exit2(&out, "tags undetermined");
    assert!(
        stderr(&out).to_lowercase().contains("tags"),
        "must say tags cannot be determined: {}",
        show(&out)
    );
    assert!(s.calls_of("done").is_empty(), "{:?}", s.calls());
    assert!(
        h.calls_of("await-measurement").is_empty(),
        "{:?}",
        h.calls()
    );
}

#[test]
fn empty_hyp_id_is_exit_2_and_backlog_done_not_called() {
    let (e, s, _) = complete(R, &["hyp:"]);
    let h = hyp_fake();
    let out = done(&e, &s, &[&h]);
    assert_exit2(&out, "empty hyp id");
    assert!(s.calls_of("done").is_empty(), "{:?}", s.calls());
    assert!(
        h.calls_of("await-measurement").is_empty(),
        "{:?}",
        h.calls()
    );
}
