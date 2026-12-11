// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-change: a re-ratification of changed spec bytes carries over
//! only the RED records of the unchanged requirements; they must take a GREEN
//! again (same CMD, current epoch, current code). Every test runs through all
//! three ratify paths: plain `fde ratify`, `fde ratify --by-ask` and
//! `fde ratify --delegated --verdict` (spec A3).
//! Run: `cargo test -p fde --test change_carry`.
//!
//! Fixture: R1 and R2 each RED then GREEN (records written directly into the
//! ledger: no test calls `fde evidence`, which cannot nest a sandbox-exec),
//! ratified; R1's statement is edited and the spec is ratified again.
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
        // test-weakening-justified: `fde evidence green` cannot run inside the
        // confinement (nested sandbox-exec), so the GREEN is seeded into the
        // ledger; "exits 0" and "exactly one record appended" were observations of
        // that command and are untestable here. What stays: with that GREEN in the
        // ledger, the carried RED is the RED of the new epoch (report below).
        ch.seed("green", "R2", &ch.cmd("R2-a"));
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

/// The accepting path of a REAL `fde evidence green` with the carried CMD:
/// accepted means it got past the "no RED of that CMD" precondition. Outside a
/// sandbox it then runs CMD and exits 0 with a GREEN appended; inside one it
/// stops at the confinement preflight (stderr names `preflight`), which is not
/// a refusal. Either way it is NOT `refused_before_run`. The other CMD below
/// is the negative twin, so the check cannot be vacuous.
#[test]
fn a_real_green_with_the_carried_cmd_is_accepted_not_refused() {
    each(|mode, p| {
        let (ch, before) = carried(mode);
        let g = ch.probe_green("R2", &ch.cmd("R2-a"));
        let accepted = code(&g) == Some(0) || stderr(&g).contains("preflight");
        note(
            p,
            mode,
            "the carried CMD is accepted (ran, or stopped at the preflight)",
            accepted && !refused_before_run(&g),
            || show(&g),
        );
        let appended = ch.ledger_bytes() != before;
        note(
            p,
            mode,
            "a GREEN is appended exactly when CMD ran (exit 0)",
            appended == (code(&g) == Some(0)),
            || format!("appended={appended}: {}", show(&g)),
        );
        let other = ch.probe_green("R2", &ch.cmd("R2-never-red"));
        note(
            p,
            mode,
            "twin: a CMD with no RED is refused before it runs",
            refused_before_run(&other),
            || show(&other),
        );
    });
}

#[test]
fn a_green_with_another_cmd_is_refused_and_writes_nothing() {
    // Control for the previous test (passes today): the refusal is as today.
    each(|mode, p| {
        let (ch, _) = carried(mode);
        let before = ch.ledger_bytes();
        let other = ch.probe_green("R2", &ch.cmd("R2-other"));
        note(
            p,
            mode,
            "refused before CMD ran (non-zero exit, no preflight failure)",
            refused_before_run(&other),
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
        // test-weakening-justified: the positive twin ("the carried CMD is
        // accepted by `fde evidence green`") needs CMD to run under confinement
        // and is untestable inside the test sandbox; the twin of the previous test
        // (seeded GREEN completes R2) covers the ledger-side rule.
    });
}

#[test]
fn with_r1_done_again_and_r2_green_verify_and_report_exit_0() {
    each(|mode, p| {
        let (ch, _) = carried(mode);
        let g1 = ch.probe_green("R1", &ch.cmd("R1-old-cmd-again"));
        note(
            p,
            mode,
            "R1 needs a new RED first",
            refused_before_run(&g1),
            || show(&g1),
        );
        ch.done("R1", "R1-b");
        ch.seed("green", "R2", &ch.cmd("R2-a"));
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
        let g = ch.probe_green("R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "green R2 refused for lack of a RED",
            refused_before_run(&g),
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
        // test-weakening-justified: the GREEN is seeded (no nested sandbox-exec);
        // "green R1 exits 0" was an observation of `fde evidence green` and is
        // untestable here. The verify below still needs the carried RED to count.
        ch.seed("green", "R1", &ch.cmd("R1-a"));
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
        // test-weakening-justified: seeded GREEN instead of `fde evidence green`
        // (untestable in the sandbox); the carried RED must still count after the
        // second edit, observed through verify.
        ch.seed("green", "R2", &ch.cmd("R2-a"));
        let v = ch.verify();
        note(
            p,
            mode,
            "with the original CMD's GREEN, R2 is neither unmeasured nor unresolved",
            !names_unmeasured(&v, "R2") && !names_unresolved(&v, "R2"),
            || show(&v),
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
        ch.seed("pass", "R3", &ch.cmd("R3-a"));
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
