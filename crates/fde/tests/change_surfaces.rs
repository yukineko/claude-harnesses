// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R5 of spec fde-change: `fde report`, `fde evidence verify`, `fde deliver`
//! and the final confirmation treat a carried-over RED as a record of the
//! ledger and show where it came from. Run:
//! `cargo test -p fde --test change_surfaces`.
//!
//! Fixture: R1 and R2 each RED then GREEN, ratified (a delegated target in a
//! linked worktree, or a human target for the documents), R1's statement
//! edited, re-ratified; R1 gets RED/GREEN again and R2 a GREEN with its
//! carried CMD.
//!
//! Exit codes are not fixed here: they are read from twin targets that are
//! refused today for the same reason (an unfinished requirement; a
//! confirmation that is pending), so "the existing exit code" is compared live.
//!
//! Controls (pass before the implementation): before the edit the documents
//! carry no carried-over marker; a pending confirmation or an unfinished
//! requirement refuses `fde deliver`. The rest fails now.
//!
//! Readings: the carried-over marker is any of `carried`, `引き継`, `引継`
//! (case-insensitive for the first); "the origin fingerprint" is the first 8
//! hex digits of the OLD spec fingerprint (`ratification.json` `fingerprint`
//! before the edit); a "ledger position" is the 1-based `EV-<n>` number.
//! Not tested: the exact wording or column of the marker, and where in
//! test-report.md/test-spec.md the origin is also printed.

mod change_support;
mod common;
mod deliver_support;

use std::fs;
use std::path::Path;

use change_support::*;
use common::{code, show, stdout};
use deliver_support::{docs, out_dir, parse_csv};

const PENDING: &str = "最終確認: 待ち";
/// Re-anchored (fde-delegate-all R7/R10): the delegated "complete" line.
const DONE: &str = "事後レビュー: 人間のレビュー待ち (ブロックしない)";

fn deliver(ch: &Ch, out: &Path) -> std::process::Output {
    ch.fde(&["deliver", "--out", out.to_str().unwrap()])
}

fn edited(spec: &Spec) -> Spec {
    spec.clone().set_statement("R1", "firsT")
}

fn is_marker(s: &str) -> bool {
    let l = s.to_lowercase();
    l.contains("carried") || s.contains("引き継") || s.contains("引継")
}

struct Run {
    ch: Ch,
    old_fp: String,
    old_red: usize,
    old_green: usize,
}

/// Done, (accepted), ratified again with R1 edited; R1 and R2 not yet green.
fn after_edit(mode: Mode) -> Run {
    let spec = Spec::std();
    let ch = Ch::new(mode, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    if mode == Mode::Delegated {
        // R7/R10: no accept step any more (was `ch.accept()`).
        let r = ch.report();
        assert!(
            stdout(&r).contains(DONE),
            "premise: complete, review line: {}",
            show(&r)
        );
    }
    let old_fp = ch.spec_fp();
    let old_red = ch.positions("R2", "red")[0];
    let old_green = ch.positions("R2", "green")[0];
    ch.set_spec(&edited(&spec));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
    Run {
        ch,
        old_fp,
        old_red,
        old_green,
    }
}

/// R1 done again, R2 green with the carried CMD.
fn finish(r: &Run) {
    r.ch.done("R1", "R1-b");
    r.ch.seed("green", "R2", &r.ch.cmd("R2-a"));
}

#[test]
fn report_shows_the_carried_position_the_origin_the_changed_requirement_and_the_ignored_count() {
    let r = after_edit(Mode::Plain);
    let rep = r.ch.report();
    let s = stdout(&rep);
    assert_ne!(
        code(&rep),
        Some(0),
        "R2 has no current GREEN yet: {}",
        show(&rep)
    );
    let carried: Vec<&str> = s.lines().filter(|l| is_marker(l)).collect();
    assert!(
        carried.iter().any(|l| l
            .split(|c: char| !c.is_ascii_digit())
            .any(|w| w == r.old_red.to_string())),
        "a carried line must give the ledger position {} of R2's RED: {s}",
        r.old_red
    );
    assert!(
        carried.iter().any(|l| l.contains(&r.old_fp[..8])),
        "a carried line must give the origin ratification fingerprint {}: {s}",
        &r.old_fp[..8]
    );
    let words = |l: &str| -> Vec<String> {
        l.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let changed: Vec<&str> = s
        .lines()
        .filter(|l| words(l).iter().any(|w| w == "changed"))
        .collect();
    assert!(
        changed.iter().any(|l| words(l).iter().any(|w| w == "R1")),
        "report must list R1 as changed: {s}"
    );
    assert!(
        !changed.iter().any(|l| words(l).iter().any(|w| w == "R2")),
        "R2 is not changed: {s}"
    );
    assert!(
        s.contains("ignored: 3 record(s) from an earlier ratification"),
        "R2's old GREEN and both records of R1 are uncounted: {s}"
    );
}

#[test]
fn deliver_is_refused_while_a_requirement_is_unfinished_with_the_existing_exit_code() {
    // Twin: R2 only has a RED (an unfinished requirement), nothing carried.
    let twin = Ch::new(Mode::Plain, &Spec::std());
    twin.done("R1", "R1-a");
    twin.red("R2", "R2-a");
    let td = out_dir();
    let want = deliver(&twin, &td.path);
    assert_ne!(
        code(&want),
        Some(0),
        "premise: the twin is refused: {}",
        show(&want)
    );
    // After the carry, R2 is in the same state.
    let r = after_edit(Mode::Plain);
    r.ch.done("R1", "R1-b");
    let od = out_dir();
    let got = deliver(&r.ch, &od.path);
    assert_eq!(
        code(&got),
        code(&want),
        "the same refusal as an unfinished requirement: {}",
        show(&got)
    );
    assert!(
        fs::read_dir(&od.path).unwrap().next().is_none(),
        "nothing is written"
    );
}

#[test]
fn deliver_on_a_delegated_target_needs_no_confirmation_after_a_carried_edit_either() {
    // Re-anchored (fde-delegate-all R7/R10; was
    // `deliver_on_a_delegated_target_is_refused_while_the_confirmation_is_pending`):
    // there is no confirmation to be pending or void any more.
    // Twin: complete delegated target, no confirmation of any kind.
    let twin = Ch::new(Mode::Delegated, &Spec::std());
    twin.done("R1", "R1-a");
    twin.done("R2", "R2-a");
    let td = out_dir();
    let want = deliver(&twin, &td.path);
    assert_eq!(
        code(&want),
        Some(0),
        "premise: a complete delegated target delivers without a confirmation: {}",
        show(&want)
    );
    // After the carry and all GREENs the run is complete again: report 0, the
    // review line, never the retired pending line.
    let r = after_edit(Mode::Delegated);
    finish(&r);
    let rep = r.ch.report();
    assert_eq!(
        code(&rep),
        Some(0),
        "the evidence is complete: {}",
        show(&rep)
    );
    assert!(
        stdout(&rep).contains(DONE) && !stdout(&rep).contains(PENDING),
        "the review line, not the retired pending line: {}",
        show(&rep)
    );
    let od = out_dir();
    let got = deliver(&r.ch, &od.path);
    assert_eq!(code(&got), Some(0), "deliver succeeds: {}", show(&got));
    assert!(
        fs::read_dir(&od.path).unwrap().next().is_some(),
        "the documents are written"
    );
}

fn r2_rows(csv: &str) -> Vec<Vec<String>> {
    parse_csv(csv)
        .into_iter()
        .filter(|r| r.first().is_some_and(|c| c == "R2"))
        .collect()
}

/// `EV-<n>` as a whole id in any document form: quoted or comma-separated in
/// the csv, `| EV-4 |` in a table cell, `合格確認 EV-4)` in a line of text. Only
/// a following digit makes it another id (`EV-4` is not `EV-41`).
fn mentions_ev(text: &str, n: usize) -> bool {
    let needle = format!("EV-{n}");
    text.match_indices(&needle).any(|(i, _)| {
        !text[i + needle.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

#[test]
fn control_the_ev_id_matcher_sees_every_document_form_and_only_whole_ids() {
    for t in [
        "\"EV-4\"",
        "\"EV-4\",\"x\"",
        "| EV-4 |",
        "合格確認 EV-4)",
        "EV-4, EV-9",
        "EV-4",
    ] {
        assert!(mentions_ev(t, 4), "{t:?}");
    }
    for t in ["EV-41", "| EV-14 |", "EV-5", ""] {
        assert!(!mentions_ev(t, 4), "{t:?}");
    }
}

#[test]
fn the_documents_keep_the_ev_id_of_the_carried_red_and_mark_it() {
    for mode in [Mode::Delegated, Mode::Plain] {
        let r = after_edit(mode);
        finish(&r);
        // R7/R10: no accept step any more (was `r.ch.accept()` for Delegated).
        let od = out_dir();
        let out = deliver(&r.ch, &od.path);
        assert_eq!(code(&out), Some(0), "[{mode:?}] deliver: {}", show(&out));
        let d = docs(&od.path);
        let rows = r2_rows(&d.csv_text());
        let new_green = r.ch.positions("R2", "green").last().copied().unwrap();
        assert_ne!(
            new_green, r.old_green,
            "premise: the new GREEN is a new record"
        );
        let red_row = rows
            .iter()
            .find(|row| row.iter().any(|c| c == &format!("EV-{}", r.old_red)))
            .unwrap_or_else(|| panic!("[{mode:?}] R2's RED keeps EV-{}: {rows:?}", r.old_red));
        assert!(
            red_row.iter().any(|c| is_marker(c)),
            "[{mode:?}] the RED row is marked as carried over: {red_row:?}"
        );
        assert!(
            red_row.iter().any(|c| c.contains(&r.old_fp[..8])),
            "[{mode:?}] the RED row names the origin fingerprint {}: {red_row:?}",
            &r.old_fp[..8]
        );
        assert!(
            rows.iter()
                .any(|row| row.iter().any(|c| c == &format!("EV-{new_green}"))),
            "[{mode:?}] R2's result is the new GREEN EV-{new_green}: {rows:?}"
        );
        for (name, text) in d.all() {
            assert!(
                !mentions_ev(&text, r.old_green),
                "[{mode:?}] {name} must not list the old GREEN EV-{} as a result",
                r.old_green
            );
        }
    }
}

#[test]
fn re_ratifying_again_makes_the_evidence_stale_and_deliver_refused() {
    // Re-anchored (R7/R10; was `re_ratifying_again_makes_the_confirmation_pending_and_deliver_refused`):
    // the stale epoch, not a void confirmation, is what stops deliver now.
    let r = after_edit(Mode::Delegated);
    finish(&r);
    let rep = r.ch.report();
    assert!(
        stdout(&rep).contains(DONE),
        "premise: complete for the new ratification, review line: {}",
        show(&rep)
    );
    let od = out_dir();
    let ok = deliver(&r.ch, &od.path);
    assert_eq!(
        code(&ok),
        Some(0),
        "premise: deliver works now: {}",
        show(&ok)
    );
    // Another spec edit, re-ratified: R1 must be GREEN again, so the run is
    // not complete and says neither the review line nor the retired pending line.
    r.ch.set_spec(&edited(&Spec::std()).set_statement("R1", "firsTT"));
    let again = r.ch.ratify();
    assert_eq!(code(&again), Some(0), "{}", show(&again));
    let rep2 = r.ch.report();
    assert_ne!(
        code(&rep2),
        Some(0),
        "R1 is not GREEN again: {}",
        show(&rep2)
    );
    assert!(
        !stdout(&rep2).contains(DONE) && !stdout(&rep2).contains(PENDING),
        "neither the review line nor the retired pending line: {}",
        show(&rep2)
    );
    let od2 = out_dir();
    let refused = deliver(&r.ch, &od2.path);
    assert_ne!(code(&refused), Some(0), "{}", show(&refused));
}

#[test]
fn control_before_the_edit_the_documents_carry_no_marker() {
    // Control (passes today).
    for mode in [Mode::Delegated, Mode::Plain] {
        let ch = Ch::new(mode, &Spec::std());
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        // R7/R10: no accept step any more (was `ch.accept()` for Delegated).
        let od = out_dir();
        let out = deliver(&ch, &od.path);
        assert_eq!(code(&out), Some(0), "[{mode:?}] {}", show(&out));
        for (name, text) in docs(&od.path).all() {
            assert!(
                !is_marker(&text),
                "[{mode:?}] {name} must carry no carried-over marker"
            );
        }
    }
}
