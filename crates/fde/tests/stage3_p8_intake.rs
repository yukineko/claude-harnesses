// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 8: `fde intake --task <BACKLOG-ID> --spec <SPEC> [TARGET]`
//! (docs/DESIGN-fde-stage3-flow-integration.md piece 8, D-3: intake begins
//! immediately).
//!
//! Written by an independent test author (CLAUDE.md 2(a)); the implementer
//! must match this contract, not edit these tests to pass.
//!
//! DECISIONS fixed by the coordinator (AI judgment, recorded here for review;
//! reversible, so decided rather than asked):
//!
//! * `intake` claims the backlog task for THIS session, then runs the same
//!   registration as `fde begin --spec <SPEC> [TARGET]`, then records the link
//!   (task id, hashkey if any, session id) in the target's fde state dir.
//! * Exit 0 ok; 1 refused (task not pending / claimed by another / target
//!   already registered); 2 undeterminable (backlog missing, abnormal exit,
//!   unparseable output, state unreadable). On 1 and 2 NOTHING is registered
//!   and NO CLAIM IS LEFT BEHIND (a claim taken before a failed begin is
//!   released).
//! * `backlog` is located like fde's P-driver does
//!   (`harness_core::plugin_bin::resolve`: plugin cache, then `$PATH`). Tests
//!   put a stub on `$PATH` with a temp HOME (no cache).
//!
//! BACKLOG CLAIM CONTRACT CHOSEN (the backlog CLI has NO claim-by-id; it has
//! only `backlog next --claim` (prints the claimed task as pretty JSON with an
//! `id` field, or `no pending tasks`) and `backlog unclaim <ID>`). Smallest
//! correct contract: fde runs `backlog next --claim`, parses `id` from the
//! JSON; if `id == --task` the claim is ours; if it is a DIFFERENT task, that
//! claim was taken by accident, so fde runs `backlog unclaim <thatid>` and
//! exits 1 (the requested task is not the next pending one, or is claimed by
//! another session); `no pending tasks` -> exit 1; non-zero exit of `next` or
//! output that is neither -> exit 2. If registration then fails, fde runs
//! `backlog unclaim <task>`. The stub logs claims it hands out (`claimed.log`)
//! and releases (`unclaim` argv) so "no claim left behind" is observable as
//! claims minus releases == empty.
//!
//! Registration is observed through the state dir (`FDE_STATE_DIR`): after a
//! refusal the state-dir snapshot must equal the one before the call.

mod common;
mod stage3_p8_support;

use std::fs;
use std::path::Path;

use common::{code, show, snapshot_files, stderr, Engagement, TEST_SESSION_ID};
use stage3_p8_support::{run, typed_engagement, Stub, HASHKEY, TASK};

fn intake(e: &Engagement, s: &Stub, with_stub: bool, args: &[&str]) -> std::process::Output {
    let mut a = vec!["intake"];
    a.extend_from_slice(args);
    run(s, with_stub, e.root(), &e.state.path, &a)
}

fn intake_ok_args(e: &Engagement) -> Vec<String> {
    vec![
        "--task".into(),
        TASK.into(),
        "--spec".into(),
        e.spec_str().into(),
    ]
}

fn as_strs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

fn state_contains(state: &Path, needle: &str) -> bool {
    snapshot_files(state)
        .values()
        .any(|b| String::from_utf8_lossy(b).contains(needle))
}

fn assert_refused(out: &std::process::Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    assert!(
        !stderr(out).trim().is_empty(),
        "{what}: a refusal must state its reason on stderr: {}",
        show(out)
    );
    assert!(
        !stderr(out).contains("unrecognized subcommand"),
        "{what}: `intake` must be a real subcommand (not a clap usage error): {}",
        show(out)
    );
}

fn assert_next_claim_called(s: &Stub, what: &str) {
    assert!(
        s.calls_of("next")
            .iter()
            .any(|c| c.iter().any(|a| a == "--claim")),
        "{what}: fde must have called `backlog next --claim`: {:?}",
        s.calls()
    );
}

#[test]
fn intake_claims_task_registers_target_and_records_link() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_eq!(code(&out), Some(0), "intake must succeed: {}", show(&out));

    let nexts = s.calls_of("next");
    assert!(
        nexts.iter().any(|c| c.iter().any(|a| a == "--claim")),
        "intake must claim via `backlog next --claim`: {:?}",
        s.calls()
    );
    assert!(
        s.leftover_claims() == vec![TASK.to_owned()],
        "the claim on the task must be kept (not released) on success: claimed={:?} released={:?}",
        s.claimed(),
        s.released()
    );

    let after = snapshot_files(&e.state.path);
    assert_ne!(before, after, "begin must have registered the target");
    assert!(
        state_contains(&e.state.path, TASK),
        "the link must record the backlog task id in the state dir"
    );
    assert!(
        state_contains(&e.state.path, HASHKEY),
        "the link must record the task hashkey (present in backlog's output)"
    );
    assert!(
        state_contains(&e.state.path, TEST_SESSION_ID),
        "the link must record the session id"
    );
    // Registration really happened: `fde status` reports the target as
    // registered with the spec but not yet ratified (exit 1). (fde-t17 R2: an
    // intake'd, unratified, evidence-free target now accepts a second `begin`
    // that replaces the spec, so "a second begin is refused" no longer proves
    // registration; this replaces that assert by intentional spec change.)
    let status = e.fde(&["status"]);
    assert_eq!(
        code(&status),
        Some(1),
        "target must be registered and unratified: {}",
        show(&status)
    );
    assert!(
        stderr(&status).contains("registered with spec"),
        "status must say the target is registered with the spec: {}",
        show(&status)
    );
}

#[test]
fn intake_registers_the_explicit_target_argument() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    let elsewhere = common::TempPlace::new("fde-cwd-");
    let mut args = intake_ok_args(&e);
    args.push(e.root().to_str().unwrap().to_owned());
    let out = run(
        &s,
        true,
        &elsewhere.path,
        &e.state.path,
        &[&["intake"], as_strs(&args).as_slice()].concat(),
    );
    assert_eq!(code(&out), Some(0), "intake TARGET: {}", show(&out));
    assert!(state_contains(&e.state.path, TASK));
}

#[test]
fn next_hands_out_a_different_task_is_refused_and_released() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns("task-other9999");
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_refused(&out, 1, "a different task claimed");
    assert!(
        s.leftover_claims().is_empty(),
        "the accidentally-taken claim must be released: claimed={:?} released={:?}",
        s.claimed(),
        s.released()
    );
    assert_eq!(snapshot_files(&e.state.path), before, "nothing registered");
}

#[test]
fn no_pending_tasks_is_refused_nothing_registered() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.script("next", "no pending tasks\n", 0);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_refused(&out, 1, "no pending tasks");
    assert!(s.leftover_claims().is_empty());
    assert_eq!(snapshot_files(&e.state.path), before);
}

#[test]
fn backlog_missing_is_undeterminable_exit_2() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, false, &as_strs(&args));
    assert_refused(&out, 2, "backlog not found");
    assert!(
        stderr(&out).contains("backlog"),
        "the reason must name the missing backlog binary: {}",
        show(&out)
    );
    assert!(
        s.calls().is_empty(),
        "the stub is off PATH: {:?}",
        s.calls()
    );
    assert_eq!(snapshot_files(&e.state.path), before);
}

#[test]
fn next_exiting_nonzero_is_exit_2_nothing_registered() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.script("next", "", 3);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_refused(&out, 2, "backlog next abnormal exit");
    assert_next_claim_called(&s, "abnormal exit");
    assert!(s.leftover_claims().is_empty());
    assert_eq!(snapshot_files(&e.state.path), before);
}

#[test]
fn unparseable_next_output_is_exit_2_nothing_registered() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.script("next", "this is not json and not 'no pending tasks'\n", 0);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_refused(&out, 2, "unparseable next output");
    assert_next_claim_called(&s, "unparseable");
    assert_eq!(snapshot_files(&e.state.path), before);
}

#[test]
fn json_without_an_id_is_exit_2_not_a_claim() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.script("next", "{\"title\": \"no id here\"}\n", 0);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_refused(&out, 2, "task JSON without id");
    assert_next_claim_called(&s, "no id");
    assert_eq!(snapshot_files(&e.state.path), before);
}

#[test]
fn already_registered_target_is_refused_and_no_claim_left() {
    let e = typed_engagement(&[("R1", "first")]);
    e.begin();
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let args = intake_ok_args(&e);
    let out = intake(&e, &s, true, &as_strs(&args));
    assert_refused(&out, 1, "target already registered");
    assert!(
        s.leftover_claims().is_empty(),
        "no claim may be left behind: claimed={:?} released={:?}",
        s.claimed(),
        s.released()
    );
    assert_eq!(snapshot_files(&e.state.path), before, "state untouched");
    assert!(!state_contains(&e.state.path, TASK), "no link recorded");
}

#[test]
fn begin_failing_after_claim_releases_the_claim() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let missing = e.spec_dir.path.join("does-not-exist.toml");
    let out = intake(
        &e,
        &s,
        true,
        &["--task", TASK, "--spec", missing.to_str().unwrap()],
    );
    let c = code(&out);
    assert!(
        !stderr(&out).contains("unrecognized subcommand"),
        "intake must exist: {}",
        show(&out)
    );
    assert_next_claim_called(&s, "begin failure");
    assert!(
        c == Some(1) || c == Some(2),
        "a failed registration must exit 1 or 2: {}",
        show(&out)
    );
    assert!(
        s.leftover_claims().is_empty(),
        "begin failed after the claim: it must be released: claimed={:?} released={:?}",
        s.claimed(),
        s.released()
    );
    assert_eq!(snapshot_files(&e.state.path), before, "nothing registered");
}

#[test]
fn missing_task_argument_does_nothing() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let out = intake(&e, &s, true, &["--spec", e.spec_str()]);
    assert_ne!(code(&out), Some(0), "--task is required: {}", show(&out));
    assert!(
        stderr(&out).contains("--task") || stderr(&out).contains("task"),
        "the usage error must name the missing --task: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).contains("unrecognized subcommand"),
        "intake must exist: {}",
        show(&out)
    );
    assert!(s.calls().is_empty(), "backlog must not be touched");
    assert_eq!(snapshot_files(&e.state.path), before);
    let _ = fs::metadata(e.root());
}
