// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `fde baseline --cmd CMD` must read TAP output (node:test etc.:
//! `ok N - name` / `not ok N - name`) as well as libtest (`test <name> ... ok`).
//!
//! Defect (verbatim): `fde: undetermined: baseline not recorded: the CMD output has no
//! `test <name> ... ok` line (exit status 1), so there is no passing set to compare against`.
//!
//! Contract pinned here:
//! * a TAP `ok` line puts its name in the record's `passed`; `not ok` never does;
//! * `# Subtest:` / `# pass N` style comment lines are not test names;
//! * `# SKIP` / `# TODO` directives are not a pass (never enter `passed`);
//! * output in neither format stays exit 2 with nothing recorded (fail-closed).
//!
//! CMDs are plain `echo` (no node dependency). Written by the test author only
//! (CLAUDE.md 2(a)); the implementer must not edit these tests.
//! Run (RED): `cargo test -p fde --test backlog_20261216_baseline_tap_format -- --ignored`
//! Run (regression guards): `cargo test -p fde --test backlog_20261216_baseline_tap_format`

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Output;

use common::{code, show, snapshot_files, stderr, stdout, Engagement};
use serde_json::Value;

fn text(o: &Output) -> String {
    format!("{}\n{}", stdout(o), stderr(o))
}

fn ratified() -> Engagement {
    Engagement::ratified(&[("R1", "first")])
}

fn baseline(e: &Engagement, cmd: &str) -> Output {
    let o = e.fde(&["baseline", "--cmd", cmd]);
    let l = text(&o).to_lowercase();
    assert!(
        !l.contains("unrecognized subcommand") && !l.contains("unexpected argument"),
        "clap usage error, not a domain result: {}",
        show(&o)
    );
    assert!(
        !(l.contains("bwrap") || l.contains("preflight") || l.contains("sandbox-exec")),
        "environment: {}",
        show(&o)
    );
    o
}

fn records(e: &Engagement) -> Vec<(PathBuf, String)> {
    snapshot_files(&e.state.path)
        .into_iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n == "baseline.json"))
        .map(|(p, b)| (p, String::from_utf8_lossy(&b).into_owned()))
        .collect()
}

fn names(v: &Value, key: &str) -> BTreeSet<String> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("record has no array `{key}`: {v}"))
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

fn set(n: &[&str]) -> BTreeSet<String> {
    n.iter().map(|s| (*s).to_owned()).collect()
}

fn the_record(e: &Engagement) -> Value {
    let recs = records(e);
    assert_eq!(recs.len(), 1, "exactly one baseline.json expected");
    serde_json::from_str(&recs[0].1).expect("record is JSON")
}

#[test]
#[ignore = "RED(aa7d4240): backlog aa7d4240"]
fn tap_ok_lines_are_the_pass_set_and_not_ok_is_excluded() {
    let e = ratified();
    let cmd = "echo 'TAP version 13'; echo '# Subtest: suite'; \
               echo 'ok 1 - alpha'; echo 'ok 2 - beta'; echo 'not ok 3 - gamma'; \
               echo '1..3'; echo '# tests 3'; echo '# pass 2'; echo '# fail 1'; exit 1";
    let o = baseline(&e, cmd);
    assert_eq!(code(&o), Some(0), "TAP output must be readable: {}", show(&o));
    let v = the_record(&e);
    let passed = names(&v, "passed");
    assert_eq!(passed, set(&["alpha", "beta"]), "pass set: {v}");
    assert!(!passed.contains("gamma"), "not ok must not pass: {v}");
}

#[test]
#[ignore = "RED(aa7d4240): backlog aa7d4240"]
fn tap_skip_and_todo_are_not_a_pass() {
    let e = ratified();
    let cmd = "echo 'ok 1 - alpha'; echo 'ok 2 - skipped one # SKIP no reason'; \
               echo 'ok 3 - todo one # TODO later'";
    let o = baseline(&e, cmd);
    assert_eq!(code(&o), Some(0), "{}", show(&o));
    let v = the_record(&e);
    let passed = names(&v, "passed");
    assert!(passed.contains("alpha"), "alpha must pass: {v}");
    assert!(
        !passed.iter().any(|n| n.contains("skipped one") || n.contains("todo one")),
        "SKIP/TODO must not enter the pass set: {v}"
    );
}

#[test]
fn tap_all_not_ok_stays_exit_2_and_records_nothing() {
    let e = ratified();
    let o = baseline(&e, "echo 'not ok 1 - alpha'; echo 'not ok 2 - beta'; exit 1");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(records(&e).is_empty(), "nothing recorded: {}", show(&o));
}

#[test]
fn output_in_neither_format_stays_exit_2() {
    for cmd in ["true", "echo hello", "echo '# pass 2'; echo '1..2'; exit 1"] {
        let e = ratified();
        let o = baseline(&e, cmd);
        assert_eq!(code(&o), Some(2), "cmd {cmd:?}: {}", show(&o));
        assert!(records(&e).is_empty(), "cmd {cmd:?}: nothing recorded");
    }
}

#[test]
fn libtest_format_still_reads() {
    let e = ratified();
    let o = baseline(&e, "echo 'test a::x ... ok'; echo 'test a::y ... ok'");
    assert_eq!(code(&o), Some(0), "{}", show(&o));
    assert_eq!(names(&the_record(&e), "passed"), set(&["a::x", "a::y"]));
}
