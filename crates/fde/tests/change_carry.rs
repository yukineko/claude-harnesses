// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-change: a re-ratification of changed spec bytes carries over
//! only the RED records of the unchanged requirements; they must take a GREEN
//! again (same CMD, current epoch, current code). Every test runs through all
//! three ratify paths: plain `fde ratify`, `fde ratify --by-ask` and
//! `fde ratify --delegated --verdict` (spec A3).
//! Run: `cargo test -p fde --test change_carry`.
//!
//! Fixture: R1 and R2 each RED then GREEN (real `fde evidence`), ratified; R1's
//! statement is edited and the spec is ratified again.
//!
//! Controls (pass before the implementation): the ledger bytes are unchanged by
//! the re-ratification; a GREEN with another CMD, and a GREEN of a requirement
//! that was edited too, are refused; a PASS of an earlier epoch is not counted;
//! `fde begin` again / `fde forget` / a 0.1.96-style ratification.json carry
//! nothing. Everything else fails now (the RED is discarded with the epoch).
//!
//! Not tested: the exact text of the refusal beyond a non-empty stderr (it is
//! "as today"); a carry-over written but crashed before `fde ratify` reports
//! success (no hook to interrupt it).

mod change_support;
mod common;
mod deliver_support;

use std::fs;

use change_support::*;
use common::{code, show, stderr, stdout};

const IDS: [&str; 4] = ["R1", "R2", "R3", "R4"];

/// R1 and R2 done, ratified; R1's statement edited and ratified again.
/// Returns the target and the ledger bytes taken just before the re-ratification.
fn carried(mode: Mode) -> (Ch, Vec<u8>) {
    let spec = Spec::std();
    let ch = Ch::new(mode, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let before = ch.ledger_bytes();
    ch.set_spec(&spec.set_statement("R1", "firsT"));
    let out = ch.ratify();
    assert_eq!(
        code(&out),
        Some(0),
        "premise: re-ratify ({mode:?}): {}",
        show(&out)
    );
    (ch, before)
}

fn each(f: impl Fn(Mode, &mut Vec<String>)) {
    let mut p = Vec::new();
    for m in MODES {
        f(m, &mut p);
    }
    assert_no_problems(p);
}

fn note(p: &mut Vec<String>, mode: Mode, what: &str, ok: bool, detail: impl FnOnce() -> String) {
    if !ok {
        p.push(format!("[{mode:?}] {what}: {}", detail()));
    }
}

#[test]
fn after_the_carry_verify_and_report_see_r2_as_red_without_a_current_green() {
    each(|mode, p| {
        let (ch, _) = carried(mode);
        let v = ch.verify();
        note(p, mode, "verify exits 1", code(&v) == Some(1), || show(&v));
        note(
            p,
            mode,
            "verify names R1 unmeasured",
            names_unmeasured(&v, "R1"),
            || show(&v),
        );
        note(
            p,
            mode,
            "verify names R2 unresolved",
            names_unresolved(&v, "R2"),
            || show(&v),
        );
        let r = ch.report();
        let s = stdout(&r);
        note(
            p,
            mode,
            "report exits non-zero",
            code(&r) != Some(0),
            || show(&r),
        );
        note(
            p,
            mode,
            "report lists R2 as unresolved, not complete",
            s.lines()
                .any(|l| l.starts_with("unresolved") && l.contains("R2")),
            || show(&r),
        );
        note(
            p,
            mode,
            "report: 0 of 2 complete",
            s.contains("complete: 0 of 2"),
            || show(&r),
        );
    });
}

#[test]
fn the_ledger_is_not_rewritten_by_the_re_ratification() {
    // Control (passes today).
    each(|mode, p| {
        let (ch, before) = carried(mode);
        note(
            p,
            mode,
            "ledger bytes identical",
            ch.ledger_bytes() == before,
            || "the ledger changed".into(),
        );
    });
}

#[test]
fn a_green_with_the_carried_cmd_needs_no_new_red_and_completes_r2() {
    each(|mode, p| {
        let (ch, before) = carried(mode);
        let n = ch.ledger()["records"].as_array().unwrap().len();
        let g = ch.ev("green", "R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "green R2 with the carried CMD exits 0",
            code(&g) == Some(0),
            || show(&g),
        );
        let after = ch.ledger()["records"].as_array().unwrap().len();
        note(
            p,
            mode,
            "exactly one record (the GREEN) was appended",
            after == n + 1,
            || format!("{n} -> {after}"),
        );
        let _ = before;
        let r = ch.report();
        let s = stdout(&r);
        note(
            p,
            mode,
            "R2 is complete (1 of 2)",
            s.contains("complete: 1 of 2"),
            || show(&r),
        );
        note(
            p,
            mode,
            "R2 is no longer unresolved",
            !s.lines()
                .any(|l| l.starts_with("unresolved") && l.contains("R2")),
            || show(&r),
        );
    });
}

#[test]
fn a_green_with_another_cmd_is_refused_and_writes_nothing() {
    // Control for the previous test (passes today): the refusal is as today.
    each(|mode, p| {
        let (ch, _) = carried(mode);
        let before = ch.ledger_bytes();
        let other = ch.green("R2", "R2-other");
        note(
            p,
            mode,
            "refused (non-zero exit)",
            code(&other) != Some(0),
            || show(&other),
        );
        note(
            p,
            mode,
            "refusal states a reason",
            !stderr(&other).trim().is_empty(),
            || show(&other),
        );
        note(
            p,
            mode,
            "nothing written",
            ch.ledger_bytes() == before,
            || "ledger changed".into(),
        );
        // Positive twin in the same fixture: the carried CMD is accepted.
        let ok = ch.ev("green", "R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "twin: the carried CMD is accepted",
            code(&ok) == Some(0),
            || show(&ok),
        );
    });
}

#[test]
fn with_r1_done_again_and_r2_green_verify_and_report_exit_0() {
    each(|mode, p| {
        let (ch, _) = carried(mode);
        let g1 = ch.green("R1", "R1-old-cmd-again");
        note(
            p,
            mode,
            "R1 needs a new RED first",
            code(&g1) != Some(0),
            || show(&g1),
        );
        ch.done("R1", "R1-b");
        let g2 = ch.ev("green", "R2", &ch.cmd("R2-a"));
        note(p, mode, "green R2", code(&g2) == Some(0), || show(&g2));
        let v = ch.verify();
        note(p, mode, "verify exits 0", code(&v) == Some(0), || show(&v));
        let r = ch.report();
        note(p, mode, "report exits 0", code(&r) == Some(0), || show(&r));
    });
}

#[test]
fn control_with_both_requirements_edited_green_r2_lacks_a_red() {
    // Control (passes today): nothing is carried for an edited requirement.
    each(|mode, p| {
        let spec = Spec::std();
        let ch = Ch::new(mode, &spec);
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        ch.set_spec(
            &spec
                .set_statement("R1", "firsT")
                .set_statement("R2", "seconD"),
        );
        let out = ch.ratify();
        note(p, mode, "re-ratify exits 0", code(&out) == Some(0), || {
            show(&out)
        });
        let before = ch.ledger_bytes();
        let g = ch.ev("green", "R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "green R2 refused for lack of a RED",
            code(&g) != Some(0),
            || show(&g),
        );
        note(
            p,
            mode,
            "with a reason",
            !stderr(&g).trim().is_empty(),
            || show(&g),
        );
        note(
            p,
            mode,
            "nothing written",
            ch.ledger_bytes() == before,
            || "ledger changed".into(),
        );
    });
}

#[test]
fn an_added_requirement_is_unmeasured_and_the_unchanged_ones_keep_their_red() {
    each(|mode, p| {
        let spec = Spec::std();
        let ch = Ch::new(mode, &spec);
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        ch.set_spec(&spec.add("R3", "third"));
        let out = ch.ratify();
        note(p, mode, "re-ratify exits 0", code(&out) == Some(0), || {
            show(&out)
        });
        let v = ch.verify();
        note(
            p,
            mode,
            "verify names R3 unmeasured",
            names_unmeasured(&v, "R3"),
            || show(&v),
        );
        note(
            p,
            mode,
            "verify names R1 unresolved",
            names_unresolved(&v, "R1"),
            || show(&v),
        );
        note(
            p,
            mode,
            "verify names R2 unresolved",
            names_unresolved(&v, "R2"),
            || show(&v),
        );
    });
}

#[test]
fn a_removed_requirement_does_not_count_and_verify_exits_0_once_r1_is_done() {
    each(|mode, p| {
        let spec = Spec::std();
        let ch = Ch::new(mode, &spec);
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        ch.set_spec(&spec.remove("R2"));
        let out = ch.ratify();
        note(p, mode, "re-ratify exits 0", code(&out) == Some(0), || {
            show(&out)
        });
        let v = ch.verify();
        note(
            p,
            mode,
            "R1 (unchanged) still needs a GREEN: verify exits 1",
            code(&v) == Some(1),
            || show(&v),
        );
        let g = ch.ev("green", "R1", &ch.cmd("R1-a"));
        note(
            p,
            mode,
            "green R1 with the carried CMD",
            code(&g) == Some(0),
            || show(&g),
        );
        let v2 = ch.verify();
        note(
            p,
            mode,
            "verify exits 0 (R2's records are not counted)",
            code(&v2) == Some(0),
            || show(&v2),
        );
        let r = ch.report();
        note(p, mode, "report exits 0", code(&r) == Some(0), || show(&r));
        note(
            p,
            mode,
            "report does not mention R2 as a requirement",
            !stdout(&r).contains("R2:"),
            || show(&r),
        );
    });
}

#[test]
fn a_red_unchanged_across_two_successive_edits_is_still_carried() {
    each(|mode, p| {
        let spec = Spec::std();
        let ch = Ch::new(mode, &spec);
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        ch.set_spec(&spec.clone().set_statement("R1", "firsT"));
        let o1 = ch.ratify();
        note(p, mode, "first edit ratifies", code(&o1) == Some(0), || {
            show(&o1)
        });
        ch.set_spec(&spec.set_statement("R1", "firsTT"));
        let o2 = ch.ratify();
        note(
            p,
            mode,
            "second edit ratifies",
            code(&o2) == Some(0),
            || show(&o2),
        );
        let m = classify(&stdout(&o2), &IDS);
        note(
            p,
            mode,
            "R2 is carried again",
            m.get("R2") == Some(&Class::Carried),
            || format!("{m:?} in {:?}", stdout(&o2)),
        );
        let g = ch.ev("green", "R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "green R2 with the original CMD",
            code(&g) == Some(0),
            || show(&g),
        );
    });
}

#[test]
fn a_green_or_pass_of_an_earlier_epoch_is_never_counted() {
    // R3 has only a PASS before the edit; R2 a RED and a GREEN. After the edit
    // neither the PASS nor the GREEN counts.
    each(|mode, p| {
        let spec = Spec::with(&[("R1", "one"), ("R2", "two"), ("R3", "three")]);
        let ch = Ch::new(mode, &spec);
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        fs::write(ch.flag("R3-a"), "").unwrap();
        let pass = ch.ev("pass", "R3", &ch.cmd("R3-a"));
        note(
            p,
            mode,
            "premise: PASS recorded",
            code(&pass) == Some(0),
            || show(&pass),
        );
        ch.set_spec(&spec.set_statement("R1", "onE"));
        let out = ch.ratify();
        note(p, mode, "re-ratify exits 0", code(&out) == Some(0), || {
            show(&out)
        });
        let v = ch.verify();
        note(
            p,
            mode,
            "R3 (PASS only, earlier epoch) is unmeasured",
            names_unmeasured(&v, "R3"),
            || show(&v),
        );
        note(
            p,
            mode,
            "R2 is unresolved, not complete",
            names_unresolved(&v, "R2"),
            || show(&v),
        );
    });
}

#[test]
fn begin_again_or_forget_between_the_ratifications_carries_nothing() {
    // Control (passes today): without the previous ratification nothing is carried.
    each(|mode, p| {
        for how in ["begin", "forget"] {
            let spec = Spec::std();
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "R1-a");
            ch.done("R2", "R2-a");
            if how == "forget" {
                let f = ch.fde(&["forget"]);
                note(p, mode, "premise: forget", code(&f) == Some(0), || show(&f));
            }
            let b = ch.fde(&["begin", "--spec", ch.spec_path.to_str().unwrap()]);
            note(p, mode, "premise: begin again", code(&b) == Some(0), || {
                show(&b)
            });
            ch.set_spec(&spec.set_statement("R1", "firsT"));
            let out = ch.ratify();
            note(
                p,
                mode,
                &format!("{how}: re-ratify exits 0"),
                code(&out) == Some(0),
                || show(&out),
            );
            let m = classify(&stdout(&out), &IDS);
            note(
                p,
                mode,
                &format!("{how}: R2 is not carried"),
                m.get("R2") != Some(&Class::Carried),
                || format!("{m:?}"),
            );
            let v = ch.verify();
            note(
                p,
                mode,
                &format!("{how}: verify reports every requirement unmeasured"),
                names_unmeasured(&v, "R1") && names_unmeasured(&v, "R2"),
                || show(&v),
            );
        }
    });
}

#[test]
fn a_0_1_96_ratification_without_requirement_fingerprints_carries_nothing() {
    // Control (passes today): the 0.1.96 form is exactly these five keys.
    each(|mode, p| {
        let spec = Spec::std();
        let ch = Ch::new(mode, &spec);
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        let full = ch.ratification();
        let old = serde_json::json!({
            "schema": 2, "spec": full["spec"], "fingerprint": full["fingerprint"],
            "head": full["head"], "dirty": full["dirty"],
        });
        fs::write(
            ch.ratification_path(),
            serde_json::to_vec_pretty(&old).unwrap(),
        )
        .unwrap();
        ch.set_spec(&spec.set_statement("R1", "firsT"));
        let out = ch.ratify();
        note(p, mode, "re-ratify exits 0", code(&out) == Some(0), || {
            show(&out)
        });
        let m = classify(&stdout(&out), &IDS);
        note(
            p,
            mode,
            "R2 is not carried",
            m.get("R2") != Some(&Class::Carried),
            || format!("{m:?}"),
        );
        let v = ch.verify();
        note(
            p,
            mode,
            "verify: R2 unmeasured",
            names_unmeasured(&v, "R2"),
            || show(&v),
        );
    });
}
