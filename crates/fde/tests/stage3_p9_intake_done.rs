// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 9: `fde intake done [TARGET]`
//! (docs/DESIGN-fde-stage3-flow-integration.md piece 9).
//!
//! Written by an independent test author (CLAUDE.md 2(a)); the implementer
//! must match this contract, not edit these tests to pass.
//!
//! DECISIONS fixed by the coordinator (AI judgment, recorded for review):
//!
//! * `fde intake done [TARGET]` acts ONLY when `fde report [TARGET]` would
//!   exit 0 (ratified, every requirement RED then GREEN). It then marks the
//!   linked backlog task done with
//!   `backlog done <id> --test <CMD> --red-rev <REV>`, where CMD is the
//!   command of a RED-recorded requirement and REV is that RED record's HEAD.
//! * `report` != 0 -> exit 1, backlog untouched (no `backlog` call at all).
//!   No intake link for the target -> exit 1, backlog untouched.
//!   `backlog done` failing (non-zero exit) or backlog not found -> exit 2.
//! * The full report-0 fixture IS feasible: the Engagement fixture of
//!   report_exit.rs (ratify + `evidence red` / `evidence green` with
//!   `test -f <flag>` commands) is reused. The target repo has exactly one
//!   commit, so the RED record's HEAD is `git rev-parse HEAD`.
//! * Stub `backlog` on PATH logs argv (see stage3_p8_support); the claim
//!   contract of piece 8 is in stage3_p8_intake.rs.

mod common;
mod stage3_p8_support;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use common::{code, git, show, stderr, Engagement, TempPlace};
use stage3_p8_support::{run, typed_engagement, Stub, TASK};

fn flag_cmd(e: &Engagement, name: &str) -> (PathBuf, String) {
    let flag = e.spec_dir.path.join(name);
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    (flag, cmd)
}

fn ev(e: &Engagement, kind: &str, req: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", cmd])
}

/// RED (flag absent) then GREEN (flag created); returns the command used.
fn red_then_green(e: &Engagement, req: &str) -> String {
    let (flag, cmd) = flag_cmd(e, &format!("flag-{req}"));
    assert_eq!(code(&ev(e, "red", req, &cmd)), Some(0), "RED {req}");
    fs::write(&flag, "").unwrap();
    assert_eq!(code(&ev(e, "green", req, &cmd)), Some(0), "GREEN {req}");
    cmd
}

fn red_only(e: &Engagement, req: &str) {
    let (_flag, cmd) = flag_cmd(e, &format!("flag-{req}"));
    assert_eq!(code(&ev(e, "red", req, &cmd)), Some(0), "RED {req}");
}

/// An intake'd, ratified target (stub claims TASK). Evidence not yet recorded.
fn intaken(reqs: &[(&str, &str)]) -> (Engagement, Stub) {
    let e = typed_engagement(reqs);
    let s = Stub::new();
    s.next_returns(TASK);
    s.with_empty_tags();
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(
        code(&out),
        Some(0),
        "fixture intake must work: {}",
        show(&out)
    );
    e.ratify();
    (e, s)
}

fn done(e: &Engagement, s: &Stub, with_stub: bool) -> Output {
    run(s, with_stub, e.root(), &e.state.path, &["intake", "done"])
}

fn assert_exit(out: &Output, want: i32, what: &str) {
    assert!(
        !stderr(out).contains("unrecognized subcommand"),
        "{what}: `intake done` must exist (not a clap usage error): {}",
        show(out)
    );
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    if want != 0 {
        assert!(
            !stderr(out).trim().is_empty(),
            "{what}: must state a reason on stderr: {}",
            show(out)
        );
    }
}

#[test]
fn report_zero_marks_the_task_done_with_red_cmd_and_head() {
    let (e, s) = intaken(&[("R1", "first"), ("R2", "second")]);
    let c1 = red_then_green(&e, "R1");
    let c2 = red_then_green(&e, "R2");
    let head = git(e.root(), &["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(code(&e.fde(&["report"])), Some(0), "fixture: report is 0");

    let out = done(&e, &s, true);
    assert_eq!(code(&out), Some(0), "intake done: {}", show(&out));

    let dones = s.calls_of("done");
    assert_eq!(
        dones.len(),
        1,
        "exactly one `backlog done`: {:?}",
        s.calls()
    );
    let argv = &dones[0];
    assert_eq!(argv.get(1).map(String::as_str), Some(TASK), "id: {argv:?}");
    let t = argv.iter().position(|a| a == "--test").expect("--test");
    let cmd = argv.get(t + 1).expect("--test value");
    assert!(
        *cmd == c1 || *cmd == c2,
        "--test must be a RED-recorded requirement's cmd ({c1:?} / {c2:?}): {argv:?}"
    );
    let r = argv
        .iter()
        .position(|a| a == "--red-rev")
        .expect("--red-rev");
    assert_eq!(
        argv.get(r + 1).map(String::as_str),
        Some(head.as_str()),
        "--red-rev must be the RED record's HEAD: {argv:?}"
    );
}

#[test]
fn explicit_target_argument_works_from_another_cwd() {
    let (e, s) = intaken(&[("R1", "first")]);
    red_then_green(&e, "R1");
    let elsewhere = TempPlace::new("fde-cwd-");
    let out = run(
        &s,
        true,
        &elsewhere.path,
        &e.state.path,
        &["intake", "done", e.root().to_str().unwrap()],
    );
    assert_eq!(code(&out), Some(0), "intake done TARGET: {}", show(&out));
    assert_eq!(s.calls_of("done").len(), 1);
}

#[test]
fn open_red_without_green_is_exit_1_backlog_untouched() {
    let (e, s) = intaken(&[("R1", "first")]);
    red_only(&e, "R1");
    assert_ne!(code(&e.fde(&["report"])), Some(0), "fixture: report != 0");
    let calls_before = s.calls().len();
    let out = done(&e, &s, true);
    assert_exit(&out, 1, "report != 0");
    assert_eq!(s.calls().len(), calls_before, "backlog must not be called");
    assert!(s.calls_of("done").is_empty());
}

#[test]
fn partial_evidence_is_exit_1_backlog_untouched() {
    let (e, s) = intaken(&[("R1", "first"), ("R2", "second")]);
    red_then_green(&e, "R1"); // R2 never measured
    let calls_before = s.calls().len();
    let out = done(&e, &s, true);
    assert_exit(&out, 1, "one requirement unmeasured");
    assert_eq!(s.calls().len(), calls_before);
}

#[test]
fn unratified_target_is_exit_1_backlog_untouched() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    s.with_empty_tags();
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(code(&out), Some(0), "fixture intake: {}", show(&out));
    let calls_before = s.calls().len();
    let out = done(&e, &s, true);
    assert_exit(&out, 1, "not ratified");
    assert_eq!(s.calls().len(), calls_before);
}

#[test]
fn no_intake_link_is_exit_1_backlog_untouched() {
    // Registered by plain `fde begin` (no intake), ratified, RED->GREEN.
    let e = Engagement::ratified(&[("R1", "first")]);
    red_then_green(&e, "R1");
    assert_eq!(code(&e.fde(&["report"])), Some(0), "fixture: report is 0");
    let s = Stub::new();
    let out = done(&e, &s, true);
    assert_exit(&out, 1, "no intake link");
    assert!(s.calls().is_empty(), "backlog untouched: {:?}", s.calls());
}

#[test]
fn backlog_done_failing_is_exit_2() {
    let (e, s) = intaken(&[("R1", "first")]);
    red_then_green(&e, "R1");
    s.script("done", "refused: red-rev is not an ancestor\n", 1);
    let out = done(&e, &s, true);
    assert_exit(&out, 2, "backlog done exited 1");
    assert_eq!(s.calls_of("done").len(), 1, "it did try: {:?}", s.calls());
}

#[test]
fn backlog_missing_at_done_time_is_exit_2() {
    let (e, s) = intaken(&[("R1", "first")]);
    red_then_green(&e, "R1");
    let calls_before = s.calls().len();
    let out = done(&e, &s, false);
    assert_exit(&out, 2, "backlog not found");
    assert_eq!(s.calls().len(), calls_before, "stub was off PATH");
}
