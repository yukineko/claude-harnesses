// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 (N4) contract tests: the `[env]` table of `<state_dir>/targets/<key>/target.toml`
//! (`up` / `ready` / `reset`, optional `ready_retries` / `ready_interval_secs` /
//! `timeout_secs`) is run by `fde evidence red|green|pass` BEFORE the CMD.
//!
//! Source of truth: `docs/specs/fde-n456.toml` R1 + assumptions A1/A2/A3.
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must match the contract, not edit these tests to pass.
//!
//! Details this file fixes where the spec is silent (change them here and in
//! the implementation together, never one side only):
//!   - `ready_retries` is the MAXIMUM NUMBER OF `ready` ATTEMPTS (>= 1). With
//!     `ready_retries = 3` and a `ready` that always fails, `ready` runs
//!     exactly 3 times, then exit 2.
//!   - env commands are shell command strings (`sh -c` semantics: `>>`, `&&`
//!     and `$(..)` work). Their cwd is NOT asserted. They write traces to an
//!     absolute path in a temp dir OUTSIDE the target (env runs outside the
//!     confinement, A2).
//!   - The evidence CMD is `touch cmd-ran; test -f fixed` (relative; it runs
//!     inside the confinement at the target root, via `sh -c`). It fails (RED)
//!     until the test creates `fixed` in the target, then succeeds (GREEN/PASS). `cmd-ran` existing in the target is
//!     the observation "the CMD ran"; its absence is "the CMD did not run".
//!   - "Nothing recorded" = the whole state dir is byte-identical before and
//!     after (target.toml itself is not touched by fde).
//!   - Failure = exit 2 and stderr containing the fixed prefix
//!     `fde: env-not-ready:`.
//!   - Where the env execution is recorded: the evidence ledger (some file
//!     under `<state>/targets/<key>/` other than `target.toml`) holds the
//!     env command string and the phrase `閉じ込めの外で実行`; `fde report`
//!     shows both in a section of its own whose heading line contains `env`
//!     (case-insensitive) and which comes before the env command lines.
//!   - The completeness disclaimer is the verbatim spec sentence
//!     `ledger の完全性は fde が保証しない`, printed by `fde report`.
//!   - Timeouts use `timeout_secs = 1` and a command that sleeps 20 s; the
//!     test must finish in well under 15 s.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use common::{code, parse_resolved, show, snapshot_files, stderr, stdout, Engagement, TempPlace};

const PREFIX: &str = "fde: env-not-ready:";
const CMD: &str = "touch cmd-ran; test -f fixed";

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn write_target_toml(e: &Engagement, body: &str) {
    let d = key_dir(e);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("target.toml"), body).unwrap();
}

fn ev(e: &Engagement, kind: &str, req: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", CMD])
}

fn cmd_ran(e: &Engagement) -> bool {
    e.root().join("cmd-ran").exists()
}

/// Make the CMD succeed from now on (the "fix").
fn fix(e: &Engagement) {
    fs::write(e.root().join("fixed"), "").unwrap();
}

fn assert_code(out: &Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

fn trace_lines(trace: &Path) -> Vec<String> {
    fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Ratified engagement + a scratch dir for traces (outside the target).
fn fx() -> (Engagement, TempPlace) {
    (
        Engagement::ratified(&[("R1", "first")]),
        TempPlace::new("fde-envtrace-"),
    )
}

/// `[env]` body from `key = <toml value>` lines.
fn env_toml(lines: &[String]) -> String {
    format!("[env]\n{}\n", lines.join("\n"))
}

/// A failed env must exit 2 with the prefix, never run the CMD, record nothing.
fn assert_env_refused(e: &Engagement, kind: &str, what: &str) {
    let before = snapshot_files(&e.state.path);
    let out = ev(e, kind, "R1");
    assert_code(&out, 2, what);
    assert!(
        stderr(&out).contains(PREFIX),
        "{what}: stderr must carry `{PREFIX}`: {}",
        show(&out)
    );
    assert!(!cmd_ran(e), "{what}: the CMD must not have run");
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "{what}: the ledger/state must be unchanged"
    );
}

// ------------------------------------------------------------ regression

#[test]
fn no_env_section_behaves_as_before() {
    let (e, _t) = fx();
    // No target.toml at all.
    assert_code(&ev(&e, "red", "R1"), 0, "RED without target.toml");
    assert!(cmd_ran(&e), "the CMD runs when there is no target.toml");
    // A target.toml that exists but has no [env] table.
    fs::remove_file(e.root().join("cmd-ran")).unwrap();
    fix(&e);
    write_target_toml(&e, "ratify = \"human\"\n");
    assert_code(
        &ev(&e, "green", "R1"),
        0,
        "GREEN with target.toml w/o [env]",
    );
    assert!(cmd_ran(&e), "the CMD runs when [env] is absent");
}

// ------------------------------------------------- order, retry, record

#[test]
fn reset_then_up_then_ready_run_in_that_order_before_the_cmd() {
    let (e, t) = fx();
    let trace = t.path.join("order");
    let tr = trace.display();
    write_target_toml(
        &e,
        &env_toml(&[
            format!("reset = \"echo reset >> {tr}\""),
            format!("up = \"echo up >> {tr}\""),
            format!("ready = \"echo ready >> {tr}\""),
            "ready_retries = 3".into(),
            "ready_interval_secs = 1".into(),
            "timeout_secs = 10".into(),
        ]),
    );
    assert_code(&ev(&e, "red", "R1"), 0, "RED with env");
    assert_eq!(trace_lines(&trace), ["reset", "up", "ready"]);
    assert!(cmd_ran(&e), "the CMD runs after a successful env");
}

#[test]
fn env_runs_for_green_and_pass_too_and_up_alone_suffices() {
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);
    let t = TempPlace::new("fde-envtrace-");
    let trace = t.path.join("t");
    write_target_toml(
        &e,
        &env_toml(&[format!("up = \"echo up >> {}\"", trace.display())]),
    );
    assert_code(&ev(&e, "red", "R1"), 0, "RED");
    fix(&e);
    assert_code(&ev(&e, "green", "R1"), 0, "GREEN");
    // PASS is refused on a requirement that has a RED, so it uses R2.
    assert_code(&ev(&e, "pass", "R2"), 0, "PASS");
    assert_eq!(
        trace_lines(&trace),
        ["up", "up", "up"],
        "up-only env (no ready) runs once per red/green/pass"
    );
}

#[test]
fn ready_is_retried_and_the_cmd_runs_after_it_succeeds() {
    let (e, t) = fx();
    let counter = t.path.join("count");
    let c = counter.display();
    // Fails on attempts 1 and 2, succeeds on attempt 3.
    let ready = format!("echo x >> {c}; [ $(wc -l < {c}) -ge 3 ]");
    write_target_toml(
        &e,
        &env_toml(&[
            "up = \"true\"".into(),
            format!("ready = \"{ready}\""),
            "ready_retries = 5".into(),
            "ready_interval_secs = 1".into(),
            "timeout_secs = 10".into(),
        ]),
    );
    assert_code(&ev(&e, "red", "R1"), 0, "RED after ready retries");
    assert_eq!(
        trace_lines(&counter).len(),
        3,
        "ready ran 3 times, then stopped"
    );
    assert!(cmd_ran(&e), "the CMD ran after ready succeeded");
    // The record was written: GREEN can use the RED.
    fs::remove_file(e.root().join("cmd-ran")).unwrap();
    fix(&e);
    assert_code(
        &ev(&e, "green", "R1"),
        0,
        "GREEN needs the RED that was recorded",
    );
}

#[test]
fn ready_that_never_succeeds_exits_2_without_running_the_cmd_or_recording() {
    let (e, t) = fx();
    let counter = t.path.join("count");
    write_target_toml(
        &e,
        &env_toml(&[
            "up = \"true\"".into(),
            format!("ready = \"echo x >> {}; exit 1\"", counter.display()),
            "ready_retries = 3".into(),
            "ready_interval_secs = 1".into(),
            "timeout_secs = 10".into(),
        ]),
    );
    assert_env_refused(&e, "red", "ready exhausted");
    assert_eq!(
        trace_lines(&counter).len(),
        3,
        "ready_retries = 3 means exactly 3 attempts"
    );
}

// ------------------------------------------------------- env failures

#[test]
fn reset_failure_exits_2_and_up_does_not_run() {
    let (e, t) = fx();
    let trace = t.path.join("t");
    write_target_toml(
        &e,
        &env_toml(&[
            "reset = \"exit 7\"".into(),
            format!("up = \"echo up >> {}\"", trace.display()),
        ]),
    );
    assert_env_refused(&e, "red", "reset non-zero");
    assert!(
        trace_lines(&trace).is_empty(),
        "up must not run after a failed reset"
    );
}

#[test]
fn up_failure_nonzero_signal_and_spawn_failure_exit_2() {
    for (what, up) in [
        ("up non-zero", "exit 3"),
        ("up killed by a signal", "kill -9 $$"),
        ("up command not found", "fde-no-such-command-xyz"),
    ] {
        for kind in ["red", "green", "pass"] {
            let (e, _t) = fx();
            // spec fde-n456 R1: env runs only after the evidence precondition. A
            // GREEN needs a recorded RED (a PASS must have none), so seed the RED
            // for green before the env is configured.
            if kind == "green" {
                assert_code(&ev(&e, "red", "R1"), 0, "seed RED without an [env]");
                fs::remove_file(e.root().join("cmd-ran")).unwrap();
            }
            write_target_toml(&e, &env_toml(&[format!("up = \"{up}\"")]));
            assert_env_refused(&e, kind, &format!("{what} ({kind})"));
        }
    }
}

#[test]
fn env_command_over_the_time_limit_exits_2_without_hanging() {
    for (what, lines) in [
        ("up hangs", vec!["up = \"sleep 20\"".to_string()]),
        (
            "ready hangs",
            vec![
                "up = \"true\"".to_string(),
                "ready = \"sleep 20\"".to_string(),
                "ready_retries = 2".to_string(),
                "ready_interval_secs = 1".to_string(),
            ],
        ),
        (
            "reset hangs",
            vec![
                "reset = \"sleep 20\"".to_string(),
                "up = \"true\"".to_string(),
            ],
        ),
    ] {
        let (e, _t) = fx();
        let mut l = lines;
        l.push("timeout_secs = 1".into());
        write_target_toml(&e, &env_toml(&l));
        let started = Instant::now();
        assert_env_refused(&e, "red", what);
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "{what}: must be cut off by timeout_secs, took {:?}",
            started.elapsed()
        );
    }
}

#[test]
fn invalid_env_config_exits_2_and_does_not_fall_back_to_no_env() {
    let cases: [(&str, String); 7] = [
        (
            "ready_retries = 0",
            env_toml(&[
                "up = \"true\"".into(),
                "ready = \"true\"".into(),
                "ready_retries = 0".into(),
            ]),
        ),
        (
            "ready_retries negative",
            env_toml(&[
                "up = \"true\"".into(),
                "ready = \"true\"".into(),
                "ready_retries = -1".into(),
            ]),
        ),
        (
            "ready_retries is a string",
            env_toml(&[
                "up = \"true\"".into(),
                "ready = \"true\"".into(),
                "ready_retries = \"3\"".into(),
            ]),
        ),
        ("up is an integer", env_toml(&["up = 123".into()])),
        (
            "timeout_secs is a string",
            env_toml(&["up = \"true\"".into(), "timeout_secs = \"x\"".into()]),
        ),
        ("[env] is a string", "env = \"true\"\n".to_string()),
        (
            "unparsable TOML that mentions [env]",
            "[env\nup = \"true\"\n= = =\n".to_string(),
        ),
    ];
    for (what, body) in cases {
        let (e, _t) = fx();
        write_target_toml(&e, &body);
        assert_env_refused(&e, "red", what);
    }
}

// ----------------------------------------- precondition ordering

#[test]
fn env_does_not_run_when_the_target_is_unratified_or_the_requirement_is_unknown() {
    // Unratified: begin only.
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let t = TempPlace::new("fde-envtrace-");
    let trace = t.path.join("t");
    let body = env_toml(&[format!("up = \"echo up >> {}\"", trace.display())]);
    write_target_toml(&e, &body);
    let out = ev(&e, "red", "R1");
    assert_ne!(
        code(&out),
        Some(0),
        "unratified must be refused: {}",
        show(&out)
    );
    assert!(
        trace_lines(&trace).is_empty(),
        "env must not run when unratified"
    );
    assert!(!cmd_ran(&e), "the CMD must not run when unratified");

    // Ratified, but the requirement does not exist in the spec.
    e.ratify();
    let out = ev(&e, "red", "R99");
    assert_ne!(
        code(&out),
        Some(0),
        "unknown req must be refused: {}",
        show(&out)
    );
    assert!(
        trace_lines(&trace).is_empty(),
        "env must not run for an unknown req"
    );
    assert!(!cmd_ran(&e));

    // Positive control: the same config on a valid request does run env, so the
    // absence above is about the precondition, not an env that never runs.
    assert_code(&ev(&e, "red", "R1"), 0, "RED on the ratified target");
    assert_eq!(
        trace_lines(&trace),
        ["up"],
        "env runs once the preconditions hold"
    );
}

// ------------------------------------------ record and report honesty

const OUTSIDE: &str = "閉じ込めの外で実行";
const DISCLAIMER: &str = "ledger の完全性は fde が保証しない";

#[test]
fn env_execution_is_recorded_and_shown_in_its_own_report_section() {
    let (e, t) = fx();
    let up = format!("echo envup-marker >> {}", t.path.join("t").display());
    write_target_toml(&e, &env_toml(&[format!("up = \"{up}\"")]));
    assert_code(&ev(&e, "red", "R1"), 0, "RED");
    fix(&e);
    assert_code(&ev(&e, "green", "R1"), 0, "GREEN");

    // The record: some state file other than target.toml carries both.
    let snap = snapshot_files(&key_dir(&e));
    let recorded: String = snap
        .iter()
        .filter(|(p, _)| p.file_name().is_none_or(|n| n != "target.toml"))
        .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        recorded.contains("envup-marker"),
        "env command must be recorded"
    );
    assert!(recorded.contains(OUTSIDE), "`{OUTSIDE}` must be recorded");

    // The report (complete RED->GREEN, so exit 0) shows it in a separate section.
    let r = e.fde(&["report"]);
    assert_code(&r, 0, "report of a complete ratified target");
    let text = format!("{}\n{}", stdout(&r), stderr(&r));
    let lines: Vec<&str> = text.lines().collect();
    let cmd_at = lines
        .iter()
        .position(|l| l.contains("envup-marker"))
        .unwrap_or_else(|| panic!("report must show the env command:\n{text}"));
    let head_at = lines[..cmd_at]
        .iter()
        .rposition(|l| l.to_lowercase().contains("env"))
        .unwrap_or_else(|| panic!("an env section heading must precede it:\n{text}"));
    assert!(head_at < cmd_at);
    assert!(
        text.contains(OUTSIDE),
        "report must say `{OUTSIDE}`:\n{text}"
    );
}

#[test]
fn report_disclaims_ledger_integrity_when_env_ran() {
    let (e, _t) = fx();
    write_target_toml(&e, &env_toml(&["up = \"true\"".into()]));
    assert_code(&ev(&e, "red", "R1"), 0, "RED");
    fix(&e);
    assert_code(&ev(&e, "green", "R1"), 0, "GREEN");
    let r = e.fde(&["report"]);
    let text = format!("{}\n{}", stdout(&r), stderr(&r));
    assert!(
        text.contains(DISCLAIMER),
        "report must state `{DISCLAIMER}`:\n{text}"
    );
}
