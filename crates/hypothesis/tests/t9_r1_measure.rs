// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t9 R1 (docs/DESIGN-fde-stage4-sources.md piece 2): `hypothesis measure
//! <ID>` runs the stored measure-cmd with `sh -c`, judges the exit status first,
//! then compares the last non-empty stdout line `metric=value` with the
//! pre-registered success / kill criteria.
//!
//! Black box: the real binary is driven as a CLI against an isolated temp HOME.
//! Store layout (`$HOME/.hypothesis/hypotheses.toml`, `[[hypotheses]]`,
//! `status = "awaiting_measurement"`, criteria as `{ metric, comparator, threshold }`)
//! is the existing on-disk format; unreadable criteria are made by writing the
//! store directly (`add` refuses them).
//!
//! Every exit-2 test also fails if stderr is a clap usage error, so that a
//! missing `measure` subcommand cannot satisfy "exit 2" by accident.
//!
//! NOT proven here: that the command measures the right thing, or that the
//! criteria are a sound bet (the command and the criteria are the user's).

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const ID: &str = "abc12345";

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hypothesis-t9r1-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn store_file(home: &Path) -> PathBuf {
    home.join(".hypothesis").join("hypotheses.toml")
}

fn hyp(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hypothesis"))
        .args(args)
        .env("HOME", home)
        .output()
        .expect("binary runs")
}

/// Like `hyp` but kills the process after `limit` so a lock deadlock fails
/// the test instead of hanging it.
fn hyp_timeout(home: &Path, args: &[&str], limit: Duration) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hypothesis"))
        .args(args)
        .env("HOME", home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("binary runs");
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let o = child.wait_with_output().unwrap();
            panic!(
                "hypothesis {args:?} did not finish within {limit:?} (lock held while CMD ran?): {}",
                out(&o)
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn out(o: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[derive(Clone)]
struct Setup {
    status: &'static str,
    cmd: Option<String>,
    /// raw TOML inline-table body, e.g. `metric = "a", comparator = "ge", threshold = 0.4`
    success: Option<String>,
    kill: Option<String>,
}

fn crit(metric: &str, cmp: &str, thr: &str) -> Option<String> {
    Some(format!(
        "metric = \"{metric}\", comparator = \"{cmp}\", threshold = {thr}"
    ))
}

/// The pre-registered pair from the spec: success `activation >= 0.4`,
/// kill `activation <= 0.2`.
fn standard(cmd: &str) -> Setup {
    Setup {
        status: "awaiting_measurement",
        cmd: Some(cmd.to_owned()),
        success: crit("activation", "ge", "0.4"),
        kill: crit("activation", "le", "0.2"),
    }
}

fn write_store(home: &Path, s: &Setup) {
    std::fs::create_dir_all(home.join(".hypothesis")).unwrap();
    let mut t = String::new();
    t.push_str("[[hypotheses]]\n");
    t.push_str(&format!("id = \"{ID}\"\n"));
    t.push_str("text = \"faster onboarding lifts activation\"\n");
    t.push_str(&format!("status = \"{}\"\n", s.status));
    t.push_str("evidence = []\nassumptions = []\nconfidence = 0.5\n");
    t.push_str("created_at = \"2026-12-13T23:02:16Z\"\nupdated_at = \"2026-12-13T23:02:16Z\"\n");
    if s.status != "open" {
        t.push_str("shipped_at = \"2026-12-13T23:02:16Z\"\n");
    }
    if let Some(c) = &s.cmd {
        // TOML basic string with `\` and `"` escaped: any command (including
        // one with single quotes) is stored verbatim.
        let esc = c.replace('\\', "\\\\").replace('"', "\\\"");
        t.push_str(&format!("measure_cmd = \"{esc}\"\n"));
    }
    if let Some(c) = &s.success {
        t.push_str(&format!("success_criterion = {{ {c} }}\n"));
    }
    if let Some(c) = &s.kill {
        t.push_str(&format!("kill_criterion = {{ {c} }}\n"));
    }
    std::fs::write(store_file(home), t).unwrap();
}

fn bytes(home: &Path) -> Vec<u8> {
    std::fs::read(store_file(home)).unwrap()
}

fn status_of(home: &Path) -> String {
    let o = hyp(home, &["list", "--json"]);
    assert_eq!(o.status.code(), Some(0), "list --json: {}", out(&o));
    let v: Vec<serde_json::Value> = serde_json::from_slice(&o.stdout).unwrap();
    v.iter()
        .find(|h| h["id"] == ID)
        .map(|h| h["status"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| panic!("hypothesis {ID} not listed: {v:?}"))
}

fn measure(home: &Path) -> Output {
    hyp_timeout(home, &["measure", ID], Duration::from_secs(60))
}

fn assert_not_usage_error(o: &Output) {
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(
        !e.contains("unrecognized subcommand") && !e.contains("Usage:"),
        "must be a real refusal, not a clap usage error (subcommand missing?): {}",
        out(o)
    );
}

/// exit 2, not a usage error, a reason on stderr, store bytes unchanged.
fn assert_undetermined(home: &Path, before: &[u8], o: &Output) {
    assert_eq!(o.status.code(), Some(2), "{}", out(o));
    assert_not_usage_error(o);
    assert!(
        !String::from_utf8_lossy(&o.stderr).trim().is_empty(),
        "a refusal states its reason on stderr: {}",
        out(o)
    );
    assert_eq!(
        bytes(home),
        before,
        "an undetermined measure must not change a byte of the store"
    );
}

fn run_undetermined(tag: &str, s: Setup) {
    let home = temp_home(tag);
    write_store(&home, &s);
    let before = bytes(&home);
    let o = measure(&home);
    assert_undetermined(&home, &before, &o);
}

/// Like `run_undetermined`, but the store itself is well-formed, so exit 2 must
/// come from `measure` actually running the CMD, not from a store parse failure.
fn run_undetermined_after_measuring(tag: &str, s: Setup) {
    let home = temp_home(tag);
    write_store(&home, &s);
    let before = bytes(&home);
    let o = measure(&home);
    assert!(
        !String::from_utf8_lossy(&o.stderr).contains("TOML parse error"),
        "fixture store must parse so that measure really ran: {}",
        out(&o)
    );
    assert_undetermined(&home, &before, &o);
}

fn json_of(o: &Output) -> serde_json::Value {
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", out(o)))
}

// ---- verdicts --------------------------------------------------------------

#[test]
fn success_met_validates_and_records_evidence() {
    let home = temp_home("validated");
    write_store(&home, &standard("echo activation=0.5"));
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_not_usage_error(&o);
    let j = json_of(&o);
    assert_eq!(j["result"], "validated", "{j}");
    assert_eq!(j["metric"], "activation", "{j}");
    assert_eq!(j["value"].as_f64(), Some(0.5), "{j}");
    assert_eq!(status_of(&home), "validated");
    let toml = std::fs::read_to_string(store_file(&home)).unwrap();
    assert!(
        toml.contains("activation=0.5"),
        "metric=value is evidence: {toml}"
    );
    assert!(
        toml.matches("echo activation=0.5").count() >= 2,
        "the measure-cmd must be recorded as evidence in addition to the stored field: {toml}"
    );
}

#[test]
fn kill_hit_rejects_and_records_reason() {
    let home = temp_home("rejected");
    write_store(&home, &standard("echo activation=0.1"));
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_not_usage_error(&o);
    let j = json_of(&o);
    assert_eq!(j["result"], "rejected", "{j}");
    assert_eq!(j["metric"], "activation", "{j}");
    assert_eq!(j["value"].as_f64(), Some(0.1), "{j}");
    assert_eq!(status_of(&home), "rejected");
    let toml = std::fs::read_to_string(store_file(&home)).unwrap();
    assert!(
        toml.contains("activation=0.1"),
        "reason carries metric=value: {toml}"
    );
    assert!(
        toml.matches("echo activation=0.1").count() >= 2,
        "the measure-cmd must be in the rejection record too: {toml}"
    );
}

#[test]
fn neither_exits_1_and_leaves_state() {
    let home = temp_home("unchanged");
    write_store(&home, &standard("echo activation=0.3"));
    let before = bytes(&home);
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert_not_usage_error(&o);
    let j = json_of(&o);
    assert_eq!(j["result"], "unchanged", "{j}");
    assert_eq!(j["metric"], "activation", "{j}");
    assert_eq!(j["value"].as_f64(), Some(0.3), "{j}");
    assert_eq!(bytes(&home), before);
    assert_eq!(status_of(&home), "awaiting-measurement");
}

#[test]
fn trailing_blank_lines_are_skipped_to_the_last_non_empty_line() {
    let home = temp_home("blanklines");
    write_store(&home, &standard("printf 'activation=0.5\\n\\n   \\n\\n'"));
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(json_of(&o)["result"], "validated");
    assert_eq!(status_of(&home), "validated");
}

#[test]
fn only_the_last_non_empty_line_counts() {
    let home = temp_home("lastline");
    write_store(&home, &standard("echo activation=0.1; echo activation=0.5"));
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(json_of(&o)["result"], "validated", "{}", out(&o));
}

// ---- command failures: exit status first -----------------------------------

#[test]
fn cmd_exit_3_is_undetermined() {
    run_undetermined("exit3", standard("exit 3"));
}

#[test]
fn cmd_exit_nonzero_wins_over_a_valid_last_line() {
    run_undetermined("exit3-valid", standard("echo activation=0.5; exit 3"));
}

#[test]
fn cmd_killed_by_signal_is_undetermined() {
    run_undetermined("sigkill", standard("kill -9 $$"));
}

#[test]
fn last_line_not_metric_value_is_undetermined() {
    run_undetermined("hello", standard("echo hello"));
}

#[test]
fn non_numeric_value_is_undetermined() {
    run_undetermined("abc", standard("echo activation=abc"));
}

#[test]
fn metric_name_differing_from_criteria_is_undetermined() {
    run_undetermined("othermetric", standard("echo retention=0.9"));
}

#[test]
fn value_inf_is_undetermined() {
    run_undetermined("inf", standard("echo activation=inf"));
}

#[test]
fn value_nan_is_undetermined() {
    run_undetermined("nan", standard("echo activation=NaN"));
}

#[test]
fn value_exponent_is_undetermined() {
    run_undetermined("exp", standard("echo activation=1e3"));
}

#[test]
fn value_with_trailing_space_is_undetermined() {
    run_undetermined_after_measuring("trail-space", standard("printf 'activation=0.5 \\n'"));
}

#[test]
fn value_with_trailing_cr_is_undetermined() {
    run_undetermined_after_measuring("trail-cr", standard("printf 'activation=0.5\\r\\n'"));
}

// ---- missing / unreadable registrations -------------------------------------

#[test]
fn missing_measure_cmd_is_undetermined() {
    let mut s = standard("unused");
    s.cmd = None;
    run_undetermined("nocmd", s);
}

#[test]
fn missing_success_is_undetermined() {
    let mut s = standard("echo activation=0.5");
    s.success = None;
    run_undetermined("nosuccess", s);
}

#[test]
fn missing_kill_is_undetermined() {
    let mut s = standard("echo activation=0.5");
    s.kill = None;
    run_undetermined("nokill", s);
}

#[test]
fn unreadable_comparator_is_undetermined() {
    // `activation ~ 0.4`: `add` refuses it, so write the store directly.
    let mut s = standard("echo activation=0.5");
    s.success = crit("activation", "~", "0.4");
    run_undetermined("badcmp", s);
}

#[test]
fn nan_threshold_is_undetermined() {
    let mut s = standard("echo activation=0.5");
    s.success = crit("activation", "ge", "nan");
    run_undetermined("nanthr", s);
}

#[test]
fn inf_threshold_is_undetermined() {
    let mut s = standard("echo activation=0.5");
    s.kill = crit("activation", "le", "inf");
    run_undetermined("infthr", s);
}

#[test]
fn success_and_kill_with_different_metrics_is_undetermined() {
    let mut s = standard("echo a=2");
    s.success = crit("a", "ge", "1");
    s.kill = crit("b", "le", "0");
    run_undetermined("diffmetric", s);
}

#[test]
fn both_success_and_kill_hit_is_undetermined() {
    let mut s = standard("echo activation=0.5");
    s.success = crit("activation", "ge", "0.1");
    s.kill = crit("activation", "le", "0.9");
    run_undetermined("bothhit", s);
}

// ---- target state / id -------------------------------------------------------

#[test]
fn validated_hypothesis_exits_1_unchanged() {
    let home = temp_home("already-validated");
    let mut s = standard("echo activation=0.1");
    s.status = "validated";
    write_store(&home, &s);
    let before = bytes(&home);
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert_not_usage_error(&o);
    assert_eq!(bytes(&home), before);
    assert_eq!(status_of(&home), "validated");
}

#[test]
fn rejected_hypothesis_exits_1_unchanged() {
    let home = temp_home("already-rejected");
    let mut s = standard("echo activation=0.5");
    s.status = "rejected";
    write_store(&home, &s);
    let before = bytes(&home);
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert_not_usage_error(&o);
    assert_eq!(bytes(&home), before);
    assert_eq!(status_of(&home), "rejected");
}

#[test]
fn open_hypothesis_exits_1_unchanged() {
    let home = temp_home("open");
    let mut s = standard("echo activation=0.5");
    s.status = "open";
    write_store(&home, &s);
    let before = bytes(&home);
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert_not_usage_error(&o);
    assert_eq!(bytes(&home), before);
    assert_eq!(status_of(&home), "open");
}

#[test]
fn unknown_id_is_undetermined() {
    let home = temp_home("unknown-id");
    write_store(&home, &standard("echo activation=0.5"));
    let before = bytes(&home);
    let o = hyp_timeout(&home, &["measure", "nosuchid"], Duration::from_secs(60));
    assert_undetermined(&home, &before, &o);
}

// ---- no lock held while CMD runs --------------------------------------------

#[test]
fn concurrent_reject_during_cmd_is_not_overwritten_and_does_not_deadlock() {
    let home = temp_home("race");
    // CMD calls the real hypothesis binary (inherits HOME) to reject the very
    // hypothesis being measured, then still prints a validating value. If the
    // store lock were held across CMD this would hang; if the state were not
    // re-checked after CMD, measure would overwrite "rejected" with "validated".
    let bin = env!("CARGO_BIN_EXE_hypothesis");
    let cmd = format!("\"{bin}\" reject {ID} --reason raced-by-other-process; echo activation=0.5");
    write_store(&home, &standard(&cmd));
    let o = measure(&home);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert_not_usage_error(&o);
    assert_eq!(
        status_of(&home),
        "rejected",
        "the concurrent reject must survive: {}",
        out(&o)
    );
    let toml = std::fs::read_to_string(store_file(&home)).unwrap();
    assert!(
        toml.contains("raced-by-other-process"),
        "the other process's reason must remain: {toml}"
    );
}
