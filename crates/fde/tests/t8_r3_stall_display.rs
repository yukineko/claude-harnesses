// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t8 R3: `fde report` shows a `停滞:` line for a stalled, unfinished target (idle: the
//! elapsed minutes; repeated_failure: the requirement and the count), `停滞: 判定不能` plus a
//! reason when the stall cannot be determined, and no `停滞:` line when it is not stalled. The
//! exit code of `fde report` is NOT changed by the stall display. The block reason of
//! `fde stop-gate` for an unfinished target carries the same line.
//! Run: `cargo test -p fde --features test-clock --test t8_r3_stall_display`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Test-author assumptions (guesses, not facts from the spec):
//! - The clock is pinned with `FDE_TEST_NOW` (unix seconds) under the cargo feature
//!   `test-clock`; the idle tests set it to the real now + 2 hours (the fixture records with the
//!   real clock, the 3600 s default limit is then exceeded) and are ignored without the feature.
//! - A repeated_failure streak is produced for real: RED then a still-failing GREEN with an
//!   impl-class output, then `fde run classify` three times (the shrink threshold); the epoch
//!   of the streak is therefore the real one.
//! - A broken streak is the file `classify-streak.json` in the target's state dir holding
//!   non-JSON bytes.
//! - A "stall line" is a line of stdout+stderr that starts with `停滞:` (leading whitespace
//!   allowed). The idle minutes are not pinned to an exact value; only that a digit appears.
//! - The stop-gate runs as the session that began the target (TEST_SESSION_ID); the block
//!   reason is `decision == "block"` in stdout JSON.

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{
    code, fde_bin, parse_resolved, show, stderr, stdout, Engagement, TempPlace, TEST_SESSION_ID,
};
use serde_json::{json, Value};

const IMPL_CMD: &str =
    "echo 'assertion failed: left == right'; echo 'detail on stderr' >&2; exit 1";

fn real_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

/// Run fde (cwd = target root) with `FDE_TEST_NOW` set.
fn fde_at(e: &Engagement, now: u64, args: &[&str]) -> Output {
    Command::new(fde_bin())
        .current_dir(e.root())
        .args(args)
        .env("FDE_STATE_DIR", &e.state.path)
        .env("CLAUDE_CODE_SESSION_ID", TEST_SESSION_ID)
        .env("FDE_TEST_NOW", now.to_string())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("spawn fde")
}

fn stop_gate(e: &Engagement, now: Option<u64>) -> Output {
    let elsewhere = TempPlace::new("fde-t8r3-cwd-");
    let payload = json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": false,
        "transcript_path": "/dev/null",
        "hook_event_name": "Stop",
    });
    let mut c = Command::new(fde_bin());
    c.current_dir(&elsewhere.path)
        .arg("stop-gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(n) = now {
        c.env("FDE_TEST_NOW", n.to_string());
    }
    let mut child = c.spawn().expect("spawn fde stop-gate");
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes());
    child.wait_with_output().expect("wait fde stop-gate")
}

fn stall_lines(out: &Output) -> Vec<String> {
    format!("{}\n{}", stdout(out), stderr(out))
        .lines()
        .filter(|l| l.trim_start().starts_with("停滞:"))
        .map(str::to_owned)
        .collect()
}

/// Ratified target, R1 RED recorded (unfinished: no GREEN).
fn unfinished() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", IMPL_CMD]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));
    e
}

/// Unfinished target whose R1 has a shrink-level streak (3 identical impl failures).
fn with_repeated_failure() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", IMPL_CMD]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));
    let green = e.fde(&["evidence", "green", "--req", "R1", "--cmd", IMPL_CMD]);
    assert_eq!(code(&green), Some(1), "failing GREEN: {}", show(&green));
    let file = e.spec_dir.path.join("impl-out.txt");
    fs::write(&file, format!("{}{}", stdout(&green), stderr(&green))).unwrap();
    for i in 0..3 {
        let c = e.fde(&[
            "run",
            "classify",
            "--req",
            "R1",
            "--exit-code",
            "1",
            "--output-file",
            file.to_str().unwrap(),
        ]);
        assert_eq!(code(&c), Some(0), "classify #{i}: {}", show(&c));
    }
    e
}

// ---- acceptance 1: idle stall shows a `停滞:` line, exit code unchanged

#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn idle_stalled_report_has_stall_line_and_exit_code_is_unchanged() {
    let e = unfinished();
    let fresh = e.fde(&["report"]);
    let baseline = code(&fresh);
    assert_eq!(baseline, Some(1), "unfinished baseline: {}", show(&fresh));
    let late = real_now() + 7200;
    let out = fde_at(&e, late, &["report"]);
    assert_eq!(
        code(&out),
        baseline,
        "the stall display must not change the exit code: {}",
        show(&out)
    );
    let lines = stall_lines(&out);
    assert_eq!(lines.len(), 1, "exactly one `停滞:` line: {}", show(&out));
    assert!(
        !lines[0].contains("判定不能"),
        "a determined idle stall is not `判定不能`: {}",
        lines[0]
    );
    assert!(
        lines[0].chars().any(|c| c.is_ascii_digit()),
        "idle line shows the elapsed minutes: {}",
        lines[0]
    );
}

// ---- repeated_failure shows requirement and count (R3 statement)

#[test]
fn repeated_failure_report_has_stall_line_with_req_and_count() {
    let e = with_repeated_failure();
    let out = e.fde(&["report"]);
    assert_eq!(code(&out), Some(1), "still unfinished: {}", show(&out));
    let lines = stall_lines(&out);
    assert_eq!(lines.len(), 1, "exactly one `停滞:` line: {}", show(&out));
    assert!(
        lines[0].contains("R1"),
        "names the requirement: {}",
        lines[0]
    );
    assert!(lines[0].contains('3'), "shows the count: {}", lines[0]);
}

// ---- acceptance 2: not stalled -> no `停滞:` line

#[test]
fn not_stalled_report_has_no_stall_line() {
    let e = unfinished();
    let out = e.fde(&["report"]);
    assert_eq!(code(&out), Some(1), "unfinished: {}", show(&out));
    assert!(
        stall_lines(&out).is_empty(),
        "a fresh, non-failing target shows no `停滞:` line: {}",
        show(&out)
    );
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        !text.contains("停滞: 判定不能"),
        "and no undetermined line either: {}",
        show(&out)
    );
}

// ---- acceptance 3: undetermined (broken streak) -> `停滞: 判定不能`, exit 1 unchanged

#[test]
fn undetermined_stall_report_says_hantei_funou_and_exit_code_stays_1() {
    let e = unfinished();
    fs::write(
        key_dir(&e).join("classify-streak.json"),
        b"this is not json",
    )
    .unwrap();
    let out = e.fde(&["report"]);
    assert_eq!(
        code(&out),
        Some(1),
        "the exit code stays 1 (report's own verdict): {}",
        show(&out)
    );
    let lines = stall_lines(&out);
    assert_eq!(lines.len(), 1, "exactly one `停滞:` line: {}", show(&out));
    assert!(
        lines[0].contains("停滞: 判定不能"),
        "`停滞: 判定不能` plus a reason: {}",
        lines[0]
    );
    assert!(
        lines[0].trim_start().len() > "停滞: 判定不能".len(),
        "a reason follows `判定不能`: {}",
        lines[0]
    );
}

// ---- acceptance 4: stop-gate block reason carries the stall line

#[test]
fn stop_gate_block_reason_contains_stall_line_for_repeated_failure() {
    let e = with_repeated_failure();
    let out = stop_gate(&e, None);
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("stop-gate stdout must be JSON ({err}): {}", show(&out)));
    assert_eq!(
        v["decision"],
        "block",
        "unfinished target blocks: {}",
        show(&out)
    );
    let reason = v["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("停滞:"),
        "block reason carries the `停滞:` line: {reason}"
    );
}

#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn stop_gate_block_reason_contains_stall_line_for_idle() {
    let e = unfinished();
    let out = stop_gate(&e, Some(real_now() + 7200));
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("stop-gate stdout must be JSON ({err}): {}", show(&out)));
    assert_eq!(
        v["decision"],
        "block",
        "unfinished target blocks: {}",
        show(&out)
    );
    let reason = v["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("停滞:"),
        "block reason carries the `停滞:` line: {reason}"
    );
}

#[test]
fn stop_gate_block_reason_has_no_stall_line_when_not_stalled() {
    let e = unfinished();
    let out = stop_gate(&e, None);
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("stop-gate stdout must be JSON ({err}): {}", show(&out)));
    assert_eq!(
        v["decision"],
        "block",
        "unfinished target blocks: {}",
        show(&out)
    );
    let reason = v["reason"].as_str().unwrap_or("");
    assert!(
        !reason.contains("停滞:"),
        "no stall line when not stalled: {reason}"
    );
}
