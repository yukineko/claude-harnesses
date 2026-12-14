// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t15 R2 (+A2): a requirement with `kind = "guard"` is complete with at
//! least one PASS in the current epoch; a normal requirement is not.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.
//!
//! The ledger is written DIRECTLY (`Ch::seed` / `Fx::append`); no test calls
//! `fde evidence record` (a nested sandbox is refused). The one `fde evidence`
//! call is the `pass` refusal after a RED, which returns before any CMD runs.
//!
//! Tests marked "control" assert today's behaviour that must not change (they
//! pass before the implementation). The rest are RED before it.
//!
//! Run: `cargo test -p fde --test t15_r2_guard_completion`.

mod change_support;
mod common;
mod deliver_support;

use std::fs;
use std::process::Output;

use serde_json::{json, Value};

use change_support::{names_unmeasured, names_unresolved, Ch, Mode, Spec};
use common::{code, show, stderr, stdout};
use deliver_support::{
    assert_ok_three, names_in, out_dir, pass, red, spec_text, std_spec, Fx, NAMES,
};

const GUARD: &str = "kind = \"guard\"";
const PASS_ONLY: &str = "PASS only, never RED then GREEN";

fn both(o: &Output) -> String {
    format!("{}\n{}", stdout(o), stderr(o))
}

/// A target with R1 (and optional R2..) ratified; `guards` get `kind = "guard"`,
/// `extra` is appended per requirement.
fn target(reqs: &[&str], guards: &[&str], extra: &[(&str, &str)]) -> Ch {
    let pairs: Vec<(&str, &str)> = reqs.iter().map(|r| (*r, "a property")).collect();
    let mut spec = Spec::with(&pairs);
    for g in guards {
        spec.req_mut(g).extra.push(GUARD.into());
    }
    for (r, line) in extra {
        spec.req_mut(r).extra.push((*line).into());
    }
    Ch::new(Mode::Plain, &spec)
}

fn guard1() -> Ch {
    target(&["R1"], &["R1"], &[])
}

fn assert_code(o: &Output, want: i32, what: &str) {
    assert_eq!(code(o), Some(want), "{what}: {}", show(o));
}

/// Both completion judges, which must agree.
fn assert_both(ch: &Ch, want: i32, what: &str) {
    assert_code(&ch.verify(), want, &format!("{what} (evidence verify)"));
    assert_code(&ch.report(), want, &format!("{what} (report)"));
}

/// Set the `os` field of every record of `req` in the ledger.
fn set_os(ch: &Ch, req: &str, os: &str) {
    let mut l = ch.ledger();
    // `os` exists from schema 4 on (T22); a schema 3 ledger with `os` is corrupt.
    l["schema"] = json!(4);
    for r in l["records"].as_array_mut().unwrap() {
        if r["req"] == req {
            r["os"] = json!(os);
            r["recorded_at"] = json!(1_700_000_000u64);
        }
    }
    ch.write_ledger(&l);
}

/// `guard` spec for the deliver fixture: `kind = "guard"` on `ids`.
fn guard_std_spec(ids: &[&str]) -> String {
    let mut s = std_spec();
    for id in ids {
        s = s.replace(
            &format!("id = \"{id}\"\n"),
            &format!("id = \"{id}\"\n{GUARD}\n"),
        );
    }
    assert!(s.contains(GUARD), "premise: the spec has a guard");
    s
}

// ---------------------------------------------------------------- completion

#[test]
fn guard_with_only_a_pass_is_complete_for_verify_and_report() {
    let ch = guard1();
    ch.seed("pass", "R1", "true");
    assert_both(&ch, 0, "guard with PASS only");
}

#[test]
fn control_normal_requirement_with_only_a_pass_is_still_incomplete() {
    let ch = target(&["R1"], &[], &[]);
    ch.seed("pass", "R1", "true");
    for (name, out) in [("verify", ch.verify()), ("report", ch.report())] {
        assert_code(&out, 1, &format!("normal PASS only ({name})"));
        assert!(
            both(&out).contains(PASS_ONLY),
            "{name} must say `{PASS_ONLY}`: {}",
            show(&out)
        );
    }
}

#[test]
fn control_guard_red_then_green_is_complete() {
    let ch = guard1();
    ch.done("R1", "R1-a");
    assert_both(&ch, 0, "guard RED then GREEN");
}

#[test]
fn control_guard_with_red_but_no_green_is_unresolved() {
    let ch = guard1();
    ch.red("R1", "R1-a");
    assert_both(&ch, 1, "guard RED only");
    assert!(
        names_unresolved(&ch.report(), "R1"),
        "R1 must be listed unresolved: {}",
        show(&ch.report())
    );
}

#[test]
fn control_guard_without_evidence_is_unmeasured() {
    let ch = guard1();
    assert_both(&ch, 1, "guard, no evidence");
    assert!(
        names_unmeasured(&ch.report(), "R1"),
        "R1 must be listed unmeasured: {}",
        show(&ch.report())
    );
}

#[test]
fn a2_guard_with_pass_then_red_needs_a_green() {
    // A2: once a RED is recorded the RED -> GREEN rule applies, a PASS before it
    // does not complete the guard.
    let ch = guard1();
    ch.seed("pass", "R1", "true");
    ch.red("R1", "R1-a");
    assert_both(&ch, 1, "guard PASS then RED, no GREEN");
    assert!(
        names_unresolved(&ch.report(), "R1"),
        "RED without GREEN is unresolved: {}",
        show(&ch.report())
    );
    ch.green("R1", "R1-a");
    assert_both(&ch, 0, "guard PASS, RED, GREEN");
}

#[test]
fn mixed_guard_pass_and_normal_pass_lists_only_the_normal_one_as_pass_only() {
    let ch = target(&["R1", "R2"], &["R1"], &[]);
    ch.seed("pass", "R1", "true");
    ch.seed("pass", "R2", "true");
    let out = ch.report();
    assert_code(&out, 1, "guard PASS + normal PASS only");
    let text = both(&out);
    let pass_only_lines: Vec<&str> = text.lines().filter(|l| l.contains("PASS only")).collect();
    assert!(
        pass_only_lines.iter().any(|l| l.contains("R2")),
        "R2 must be listed as PASS only: {}",
        show(&out)
    );
    assert!(
        !pass_only_lines.iter().any(|l| l.contains("R1")),
        "the guard R1 must not be listed as PASS only: {}",
        show(&out)
    );
}

// ---------------------------------------------------------------- platforms

#[test]
fn guard_with_macos_platforms_and_an_os_less_pass_does_not_count_on_linux() {
    // schema 3 record (no `os`): T22 does not count it for a platforms requirement.
    let ch = target(&["R1"], &["R1"], &[("R1", "platforms = [\"macos\"]")]);
    ch.seed("pass", "R1", "true");
    let out = ch.report();
    assert_code(&out, 1, "macos guard, os-less PASS, on Linux");
}

#[test]
fn guard_with_linux_platforms_and_a_native_linux_pass_is_complete() {
    // Positive counterpart of the test above (a PASS that does count).
    let ch = target(&["R1"], &["R1"], &[("R1", "platforms = [\"linux\"]")]);
    ch.seed("pass", "R1", "true");
    set_os(&ch, "R1", "linux");
    assert_both(&ch, 0, "linux guard, PASS recorded on linux");
}

// ---------------------------------------------------------------- run next

#[test]
fn run_next_lists_a_pass_complete_guard_in_neither_red_nor_green() {
    let ch = target(&["R1", "R2"], &["R1"], &[]);
    ch.seed("pass", "R1", "true");
    let out = ch.fde(&["run", "next"]);
    assert_code(&out, 0, "run next");
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|e| panic!("run next stdout is not JSON ({e}): {}", show(&out)));
    let par = v
        .get("parallel")
        .unwrap_or_else(|| panic!("no `parallel`: {v}"));
    for group in ["red", "green"] {
        let ids: Vec<String> = par[group]
            .as_array()
            .unwrap_or_else(|| panic!("parallel.{group} is not an array: {v}"))
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        assert!(
            !ids.iter().any(|i| i == "R1"),
            "PASS-complete guard R1 must not be in parallel.{group}: {v}"
        );
    }
    // R2 (normal, no evidence) is still to do.
    assert!(
        par["red"].as_array().unwrap().iter().any(|x| x == "R2"),
        "normal R2 stays in parallel.red: {v}"
    );
}

// ---------------------------------------------------------------- re-ratification (A3 of fde-change)

#[test]
fn adding_kind_guard_after_a_pass_re_ratifies_to_unmeasured() {
    let ch = target(&["R1"], &[], &[]);
    ch.seed("pass", "R1", "true");
    assert_code(&ch.report(), 1, "premise: normal PASS only is incomplete");
    let mut spec = Spec::with(&[("R1", "a property")]);
    spec.req_mut("R1").extra.push(GUARD.into());
    ch.set_spec(&spec);
    assert_code(&ch.ratify(), 0, "premise: re-ratify with kind = guard");
    let out = ch.report();
    assert_code(
        &out,
        1,
        "the old PASS must not count for the changed requirement",
    );
    assert!(
        names_unmeasured(&out, "R1"),
        "R1 must be unmeasured (requirement fingerprint changed): {}",
        show(&out)
    );
}

#[test]
fn removing_kind_guard_after_a_red_does_not_carry_the_red() {
    let ch = guard1();
    ch.red("R1", "R1-a");
    assert_code(&ch.report(), 1, "premise: guard RED only is unresolved");
    ch.set_spec(&Spec::with(&[("R1", "a property")]));
    assert_code(&ch.ratify(), 0, "premise: re-ratify without kind");
    let out = ch.report();
    assert_code(
        &out,
        1,
        "RED must not be carried to the changed requirement",
    );
    assert!(
        names_unmeasured(&out, "R1"),
        "R1 must be unmeasured, not unresolved (RED not carried): {}",
        show(&out)
    );
}

// ---------------------------------------------------------------- evidence pass after RED

#[test]
fn control_evidence_pass_after_a_red_of_a_guard_is_refused() {
    let ch = guard1();
    ch.red("R1", "R1-a");
    let out = ch.fde(&["evidence", "pass", "--req", "R1", "--cmd", "true"]);
    assert_code(&out, 1, "PASS after RED");
    assert!(
        both(&out).contains("has a recorded RED"),
        "must say `has a recorded RED`: {}",
        show(&out)
    );
}

// ---------------------------------------------------------------- deliver / dirty

#[test]
fn deliver_writes_the_documents_for_a_guard_completed_by_a_pass() {
    let fx = Fx::human(&guard_std_spec(&["R1", "R2"]));
    fx.append(&[pass("R1", "cmd one"), pass("R2", "cmd two")]);
    fx.assert_report(0, "all requirements are guards completed by PASS");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    let mut want: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(names_in(&od.path), want, "the three documents");
}

#[test]
fn deliver_writes_the_documents_for_a_guard_pass_plus_a_normal_red_green() {
    let fx = Fx::human(&guard_std_spec(&["R1"]));
    fx.append(&[
        pass("R1", "cmd one"),
        red("R2", "cmd two"),
        deliver_support::green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "guard PASS + normal RED->GREEN");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
}

#[test]
fn dirty_last_pass_of_a_guard_counts_for_report_but_deliver_refuses() {
    let fx = Fx::human(&guard_std_spec(&["R1", "R2"]));
    fx.append(&[pass("R1", "cmd one").dirty(), pass("R2", "cmd two")]);
    fx.assert_report(
        0,
        "dirty last PASS of a guard still completes it for report",
    );
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_code(&o, 1, "deliver with a dirty last PASS of a guard");
    assert!(
        names_in(&od.path).is_empty(),
        "no document may be written: {:?}",
        names_in(&od.path)
    );
    assert!(
        !stderr(&o).trim().is_empty(),
        "the refusal must say why: {}",
        show(&o)
    );
}

#[test]
fn dirty_pass_is_resolved_by_a_clean_pass() {
    // The "last PASS" is the one that counts: a later clean PASS lifts the refusal.
    let fx = Fx::human(&guard_std_spec(&["R1", "R2"]));
    fx.append(&[pass("R1", "cmd one").dirty(), pass("R2", "cmd two")]);
    fx.append(&[pass("R1", "cmd one")]);
    fx.assert_report(0, "guard with a later clean PASS");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    let _ = fs::metadata(&od.path).unwrap();
}

#[test]
fn control_normal_requirement_pass_only_does_not_deliver() {
    let fx = Fx::human(&std_spec());
    fx.append(&[pass("R1", "cmd one"), pass("R2", "cmd two")]);
    fx.assert_report(1, "normal PASS only");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ne!(code(&o), Some(0), "deliver must refuse: {}", show(&o));
    assert!(names_in(&od.path).is_empty(), "nothing written");
}

#[test]
fn control_spec_text_helper_accepts_a_requirement_table_without_kind() {
    // Guards the fixture itself: the guard spec differs from the plain one only by the kind line.
    let plain = spec_text(&[("R1", "first requirement", &["R1 acceptance one"])]);
    let g = plain.replace("id = \"R1\"\n", &format!("id = \"R1\"\n{GUARD}\n"));
    assert_eq!(g.matches(GUARD).count(), 1);
}
