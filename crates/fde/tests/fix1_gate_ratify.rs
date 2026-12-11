// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-fix1: the gate allows `fde ratify --delegated --verdict V TARGET`
//! exactly when it allows the form without TARGET.
//! Run: `cargo test -p fde --test fix1_gate_ratify`.
//!
//! Gate answers are read from the real `fde gate` (PreToolUse payload, cwd
//! outside the target unless stated). The refusals are paired, in the same
//! fixture, with the allowed form (an implementation that denies everything
//! fails the positive tests; one that allows everything fails the denials).
//! Controls (pass before the implementation): the TARGET-less form, every
//! shape that must stay denied, the human/broken-config denials, and the
//! regressions of the other single invocations the skill documents.
//!
//! Not tested: the exact deny wording beyond the two phrases the spec names
//! (`fde ratify --by-ask` and the human Ask).

mod common;
mod fix1_support;

use std::fs;
use std::os::unix::fs::symlink;

use common::{code, run_fde, show, stdout};
use fix1_support::*;

fn form(v: &std::path::Path, target: &str) -> String {
    format!("fde ratify --delegated --verdict {} {target}", v.display())
}

#[test]
fn target_form_is_allowed_from_outside_by_absolute_and_relative_path() {
    let r = Reg::new();
    let v = r.verdict();
    let outside = r.outside();
    let mut problems = Vec::new();
    let abs = form(&v, r.wt.to_str().unwrap());
    if let Err(e) = allowed(&r.gate(&outside, &abs)) {
        problems.push(format!("absolute TARGET, cwd outside: {abs}\n  {e}"));
    }
    // relative: cwd is the directory that holds the worktree directory `wt`
    let parent = r.wt.parent().unwrap().to_path_buf();
    let rel = form(&v, "wt");
    if let Err(e) = allowed(&r.gate(&parent, &rel)) {
        problems.push(format!(
            "relative TARGET from {}: {rel}\n  {e}",
            parent.display()
        ));
    }
    assert_no_problems(problems);
}

#[test]
fn target_form_gives_the_same_answer_with_cwd_inside_the_target() {
    let r = Reg::new();
    let v = r.verdict();
    let mut problems = Vec::new();
    for t in [r.wt.to_str().unwrap(), "."] {
        let c = form(&v, t);
        if let Err(e) = allowed(&r.gate(&r.wt, &c)) {
            problems.push(format!("cwd inside, TARGET {t:?}: {c}\n  {e}"));
        }
    }
    assert_no_problems(problems);
}

#[test]
fn form_without_target_is_still_allowed_inside_the_target() {
    // Control (passes today).
    let r = Reg::new();
    let c = format!("fde ratify --delegated --verdict {}", r.verdict().display());
    allowed(&r.gate(&r.wt, &c)).unwrap();
}

#[test]
fn human_target_and_broken_target_toml_still_deny_the_target_form() {
    let r = Reg::new();
    let v = r.verdict();
    let outside = r.outside();
    let c = form(&v, r.wt.to_str().unwrap());
    // premise/positive twin: before the config is changed the form is the allowed one
    // (so the denials below are the config's doing, not the shape's).
    let before = r.gate(&outside, &c);
    let twin_ok = allowed(&before);
    r.set_config("ratify = \"human\"\n");
    let human = r.gate(&outside, &c);
    denied(&human).unwrap();
    let why = reason(&human);
    assert!(
        why.contains("fde ratify --by-ask"),
        "the reason must point to `fde ratify --by-ask`: {why}"
    );
    assert!(
        why.contains("AskUserQuestion"),
        "the reason must say a human Ask is needed: {why}"
    );
    r.set_config("ratify = [\n");
    denied(&r.gate(&outside, &c)).unwrap();
    twin_ok.expect("positive twin: the same string is allowed for a delegated target");
}

#[test]
fn shapes_outside_the_exact_form_stay_denied() {
    let r = Reg::new();
    let v = r.verdict();
    let outside = r.outside();
    let t = r.wt.to_str().unwrap().to_string();
    let vs = v.display().to_string();
    let spec = r.spec.display().to_string();
    let cases: Vec<(&str, String)> = vec![
        (
            "--spec appended",
            format!("fde ratify --delegated --verdict {vs} {t} --spec {spec}"),
        ),
        (
            "extra word",
            format!("fde ratify --delegated --verdict {vs} {t} extra"),
        ),
        (
            "semicolon chain",
            format!("fde ratify --delegated --verdict {vs} {t}; echo hi"),
        ),
        (
            "redirect",
            format!("fde ratify --delegated --verdict {vs} {t} > out.txt"),
        ),
        (
            "command substitution",
            format!("fde ratify --delegated --verdict {vs} $(echo {t})"),
        ),
        (
            "quoted TARGET",
            format!("fde ratify --delegated --verdict {vs} \"{t}\""),
        ),
        (
            "two TARGETs",
            format!("fde ratify --delegated --verdict {vs} {t} {t}"),
        ),
        (
            "TARGET starting with -",
            format!("fde ratify --delegated --verdict {vs} -{t}"),
        ),
        ("no --delegated", format!("fde ratify --verdict {vs} {t}")),
        ("plain ratify TARGET", format!("fde ratify {t}")),
    ];
    let mut problems = Vec::new();
    for (what, c) in &cases {
        if let Err(e) = denied(&r.gate(&outside, c)) {
            problems.push(format!("{what}: {c}\n  {e}"));
        }
    }
    assert_no_problems(problems);
}

#[test]
fn the_allowed_string_runs_from_outside_and_the_target_is_then_delegated() {
    let r = Reg::new();
    let v = r.verdict();
    let outside = r.outside();
    let c = form(&v, r.wt.to_str().unwrap());
    allowed(&r.gate(&outside, &c)).expect("the gate must allow the string that is then run");
    let argv: Vec<&str> = c.split_whitespace().skip(1).collect();
    let run = run_fde(&outside, &r.state, &argv);
    assert_eq!(
        code(&run),
        Some(0),
        "the allowed string must succeed from outside: {}",
        show(&run)
    );
    let st = run_fde(&outside, &r.state, &["status", r.wt.to_str().unwrap()]);
    assert_eq!(code(&st), Some(0), "{}", show(&st));
    assert!(
        stdout(&st).contains("delegated"),
        "status must say the ratification is delegated: {}",
        show(&st)
    );
}

#[test]
fn symlink_to_a_human_target_is_denied_and_to_a_delegated_target_allowed() {
    let r = Reg::new();
    let (human_wt, _) = r.add_target(true);
    let v = r.verdict();
    let outside = r.outside();
    let to_delegated = outside.join("to-delegated");
    let to_human = outside.join("to-human");
    symlink(&r.wt, &to_delegated).unwrap();
    symlink(&human_wt, &to_human).unwrap();
    let ok = allowed(&r.gate(&outside, &form(&v, to_delegated.to_str().unwrap())));
    denied(&r.gate(&outside, &form(&v, to_human.to_str().unwrap()))).unwrap();
    ok.expect("control: the same shape through a symlink to a delegated target is allowed");
}

#[test]
fn other_single_invocations_the_skill_documents_stay_allowed_and_forget_stays_denied() {
    // Regression (observed allowed at 0.1.91): all pass before the implementation.
    let r = Reg::new();
    let outside = r.outside();
    let t = r.wt.to_str().unwrap().to_string();
    let spec = r.spec.display().to_string();
    let mut problems = Vec::new();
    for c in [
        format!("fde status {t}"),
        format!("fde report {t}"),
        format!("fde run next {t}"),
        format!("fde begin {t} --spec {spec}"),
        format!("fde ratify --by-ask {t}"),
        format!("fde forget --by-ask {t}"),
    ] {
        if let Err(e) = allowed(&r.gate(&outside, &c)) {
            problems.push(format!("unratified: {c}\n  {e}"));
        }
    }
    if let Err(e) = denied(&r.gate(&outside, &format!("fde forget {t}"))) {
        problems.push(format!(
            "`fde forget TARGET` without --by-ask must stay denied\n  {e}"
        ));
    }
    r.ratify_delegated();
    let d = r.outside();
    for c in [
        format!("fde evidence verify {t}"),
        format!("fde deliver {t} --out {}", d.display()),
    ] {
        if let Err(e) = allowed(&r.gate(&outside, &c)) {
            problems.push(format!("ratified: {c}\n  {e}"));
        }
    }
    assert_no_problems(problems);
    let _ = fs::metadata(&r.wt);
}
