// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! push-review-94d8862c4 W2-1: `hypothesis measure` ran the saved `measure_cmd`
//! via `sh -c` with no time limit, so a command that never ends hung the caller
//! forever (no verdict, no state change, but no exit either).
//!
//! CONTRACT (coordinator decision 2026-12-14, reversible; recorded as a D for
//! review): the measurement has a wall-clock limit.
//! * Env `HYPOTHESIS_MEASURE_TIMEOUT_SECS` (positive integer) overrides the limit;
//!   unset = a built-in default (not pinned here).
//! * Limit exceeded -> the whole process group of the command is killed, exit 2
//!   (undeterminable), a reason on stderr naming the timeout, store byte-identical,
//!   hypothesis stays `awaiting-measurement`.
//! * An env value that is not a positive integer is undeterminable config:
//!   exit 2, the command is NOT run, state unchanged (never "no limit").

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hypothesis-w21-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hyp(home: &Path, args: &[&str], timeout: Option<&str>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hypothesis"));
    c.args(args).env("HOME", home);
    match timeout {
        Some(t) => c.env("HYPOTHESIS_MEASURE_TIMEOUT_SECS", t),
        None => c.env_remove("HYPOTHESIS_MEASURE_TIMEOUT_SECS"),
    };
    c.output().expect("binary runs")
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
    let o = hyp(home, &["list", "--json"], None);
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

fn awaiting(home: &Path, measure_cmd: &str) -> String {
    let o = hyp(
        home,
        &[
            "add",
            "ship it",
            "--measure-cmd",
            measure_cmd,
            "--success",
            "act >= 0.4",
            "--kill",
            "act <= 0.2",
        ],
        None,
    );
    assert_eq!(o.status.code(), Some(0), "fixture add: {}", show(&o));
    let id = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    let o = hyp(home, &["await-measurement", &id], None);
    assert_eq!(o.status.code(), Some(0), "fixture await: {}", show(&o));
    id
}

/// Control (anti-vacuity): a command that finishes inside the limit still
/// reaches a verdict, so the limit does not break normal measurement.
#[test]
fn command_within_the_limit_still_validates() {
    let home = temp_home("ok");
    let id = awaiting(&home, "echo act=0.5");
    let o = hyp(&home, &["measure", &id], Some("30"));
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(status_of(&home, &id), "validated");
}

#[test]
fn command_over_the_limit_is_killed_and_undeterminable() {
    let home = temp_home("slow");
    let marker = home.join("late.marker");
    // The grandchild `touch` would run after 4 s; the limit is 1 s, so the
    // whole process group must be gone before it fires.
    let cmd = format!("sleep 4; touch {}; echo act=0.5", marker.display());
    let id = awaiting(&home, &cmd);
    let before = store_bytes(&home);

    let t0 = Instant::now();
    let o = hyp(&home, &["measure", &id], Some("1"));
    let took = t0.elapsed();

    assert_eq!(
        o.status.code(),
        Some(2),
        "timeout must be exit 2: {}",
        show(&o)
    );
    assert!(
        took < Duration::from_secs(3),
        "measure must return at the limit, took {took:?}: {}",
        show(&o)
    );
    let err = String::from_utf8_lossy(&o.stderr).to_lowercase();
    assert!(
        err.contains("timed out") || err.contains("timeout"),
        "stderr must name the timeout: {}",
        show(&o)
    );
    assert_eq!(store_bytes(&home), before, "state must be unchanged");
    assert_eq!(status_of(&home, &id), "awaiting-measurement");

    std::thread::sleep(Duration::from_secs(5));
    assert!(
        !marker.exists(),
        "the timed-out command's process group must be killed (marker {} appeared)",
        marker.display()
    );
}

#[test]
fn invalid_timeout_env_is_undeterminable_and_does_not_run_the_command() {
    for bad in ["0", "-3", "abc", ""] {
        let home = temp_home("bad");
        let marker = home.join("ran.marker");
        let cmd = format!("touch {}; echo act=0.5", marker.display());
        let id = awaiting(&home, &cmd);
        let before = store_bytes(&home);
        let o = hyp(&home, &["measure", &id], Some(bad));
        assert_eq!(
            o.status.code(),
            Some(2),
            "timeout env {bad:?} must be exit 2: {}",
            show(&o)
        );
        assert!(
            !marker.exists(),
            "timeout env {bad:?}: the command must not run"
        );
        assert_eq!(store_bytes(&home), before, "{bad:?}: state unchanged");
        assert_eq!(status_of(&home, &id), "awaiting-measurement");
    }
}
