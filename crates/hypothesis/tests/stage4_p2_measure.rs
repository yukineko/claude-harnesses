// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 2 (docs/DESIGN-fde-stage4-sources.md): `hypothesis measure <id>`.
//!
//! Runs the saved `measure_cmd` (piece 1), judges the subprocess exit status
//! FIRST, then compares the last stdout line `metric=value` against the
//! pre-registered `--success` / `--kill` criteria. Build != validate: anything
//! unobservable / undeterminable keeps the hypothesis `awaiting-measurement`.
//!
//! INTERFACE ASSUMPTIONS (design table row 2 fixes: unobservable -> exit 2 and
//! state unchanged; neither criterion hit -> exit 1, stays awaiting):
//! * success criterion met -> status `validated`, exit 0.
//! * kill criterion hit -> status `rejected`, exit 0 (the design gives no code for
//!   a rejection; 0 = "measure reached a verdict" is assumed).
//! * every test starts from an `awaiting-measurement` hypothesis
//!   (`await-measurement <id>` first), the state a shipped build leaves it in.
//! * the command is run through `sh -c` with stdout captured.
//! * "state unchanged" = the bytes of `$HOME/.hypothesis/hypotheses.toml`.
//!
//! Each failing case also asserts the failure is NOT clap's "unrecognized
//! subcommand" usage error (which is also exit 2): a missing subcommand must not
//! satisfy an "exit 2" assertion by accident.
//!
//! NOT proven here: that an LLM-chosen measure command is a sound measurement, or
//! that pre-registered thresholds are well chosen (author's responsibility).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hypothesis-s4p2-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hyp(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hypothesis"))
        .args(args)
        .env("HOME", home)
        .output()
        .expect("binary runs")
}

fn show(o: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn store_bytes(home: &Path) -> Vec<u8> {
    std::fs::read(home.join(".hypothesis").join("hypotheses.toml")).unwrap_or_default()
}

fn status_of(home: &Path, id: &str) -> String {
    let o = hyp(home, &["list", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).expect("list --json is JSON");
    v.as_array()
        .unwrap()
        .iter()
        .find(|h| h["id"] == id)
        .unwrap_or_else(|| panic!("id {id} not listed: {}", show(&o)))["status"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A shipped (awaiting-measurement) hypothesis with criteria
/// success `act >= 0.4` / kill `act <= 0.2` and the given measure command.
fn awaiting(home: &Path, measure_cmd: &str) -> String {
    awaiting_with(home, measure_cmd, true)
}

fn awaiting_with(home: &Path, measure_cmd: &str, criteria: bool) -> String {
    let mut args = vec!["add", "ship it", "--measure-cmd", measure_cmd];
    if criteria {
        args.extend(["--success", "act >= 0.4", "--kill", "act <= 0.2"]);
    }
    let o = hyp(home, &args);
    assert_eq!(o.status.code(), Some(0), "fixture add: {}", show(&o));
    let id = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    let o = hyp(home, &["await-measurement", &id]);
    assert_eq!(o.status.code(), Some(0), "fixture await: {}", show(&o));
    id
}

fn measure_exists(o: &Output) {
    let err = String::from_utf8_lossy(&o.stderr).to_lowercase();
    assert!(
        !err.contains("unrecognized subcommand") && !err.contains("usage:"),
        "`hypothesis measure` must exist (not a clap usage error): {}",
        show(o)
    );
}

/// Run `measure <id>` and require: exit 2, a stated reason, state byte-identical,
/// still awaiting-measurement.
fn assert_undeterminable(home: &Path, id: &str, what: &str) {
    let before = store_bytes(home);
    let o = hyp(home, &["measure", id]);
    measure_exists(&o);
    assert_eq!(o.status.code(), Some(2), "{what}: {}", show(&o));
    assert!(
        !o.stderr.is_empty(),
        "{what}: must state a reason on stderr: {}",
        show(&o)
    );
    assert_eq!(store_bytes(home), before, "{what}: state must be unchanged");
    assert_eq!(
        status_of(home, id),
        "awaiting-measurement",
        "{what}: must stay awaiting-measurement (never validated by default)"
    );
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn success_criterion_met_validates_and_really_ran_the_command() {
    let home = temp_home("ok");
    let marker = home.join("ran.marker");
    // noise first: only the LAST stdout line is the measurement.
    let cmd = format!("echo noise; touch {}; echo act=0.5", marker.display());
    let id = awaiting(&home, &cmd);
    let o = hyp(&home, &["measure", &id]);
    measure_exists(&o);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert!(marker.exists(), "measure must actually run the saved command");
    assert_eq!(status_of(&home, &id), "validated", "{}", show(&o));
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn kill_criterion_hit_rejects() {
    let home = temp_home("kill");
    let id = awaiting(&home, "echo act=0.1");
    let o = hyp(&home, &["measure", &id]);
    measure_exists(&o);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(status_of(&home, &id), "rejected", "{}", show(&o));
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn neither_criterion_met_stays_awaiting_exit_1() {
    let home = temp_home("between");
    let id = awaiting(&home, "echo act=0.3");
    let before = store_bytes(&home);
    let o = hyp(&home, &["measure", &id]);
    measure_exists(&o);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(status_of(&home, &id), "awaiting-measurement", "{}", show(&o));
    assert_eq!(store_bytes(&home), before, "state must be unchanged");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn nonzero_exit_is_judged_first_even_if_output_satisfies_success() {
    let home = temp_home("rc");
    let id = awaiting(&home, "echo act=0.9; exit 3");
    assert_undeterminable(&home, &id, "exit 3 with a passing metric line");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn signal_death_is_undeterminable_even_if_output_satisfies_success() {
    let home = temp_home("sig");
    let id = awaiting(&home, "echo act=0.9; kill -KILL $$");
    assert_undeterminable(&home, &id, "killed by SIGKILL after printing a passing line");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn output_not_metric_equals_value_is_undeterminable() {
    let home = temp_home("fmt");
    let id = awaiting(&home, "echo all good");
    assert_undeterminable(&home, &id, "free-text output");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn only_the_last_line_counts() {
    let home = temp_home("last");
    let id = awaiting(&home, "echo act=0.9; echo done");
    assert_undeterminable(&home, &id, "passing line followed by a non-metric last line");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn empty_output_is_undeterminable() {
    let home = temp_home("empty");
    let id = awaiting(&home, "true");
    assert_undeterminable(&home, &id, "exit 0 with no output");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn non_numeric_value_is_undeterminable() {
    let home = temp_home("nan");
    let id = awaiting(&home, "echo act=high");
    assert_undeterminable(&home, &id, "non-numeric value");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn metric_name_mismatch_is_undeterminable() {
    let home = temp_home("name");
    let id = awaiting(&home, "echo other=0.9");
    assert_undeterminable(&home, &id, "metric name differs from the criteria's");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn no_criteria_registered_is_undeterminable_never_validated() {
    let home = temp_home("nocrit");
    let id = awaiting_with(&home, "echo act=0.9", false);
    assert_undeterminable(&home, &id, "no pre-registered criteria");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn no_measure_cmd_saved_is_undeterminable() {
    let home = temp_home("nocmd");
    let o = hyp(
        &home,
        &["add", "no cmd", "--success", "act >= 0.4", "--kill", "act <= 0.2"],
    );
    let id = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    assert_eq!(hyp(&home, &["await-measurement", &id]).status.code(), Some(0));
    assert_undeterminable(&home, &id, "no measure_cmd on the record");
}

#[test]
#[ignore = "RED(2f09c189): stage-4 p2 hypothesis measure not implemented"]
fn unknown_id_is_exit_2() {
    let home = temp_home("unknown");
    let o = hyp(&home, &["measure", "no-such-id"]);
    measure_exists(&o);
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
}
