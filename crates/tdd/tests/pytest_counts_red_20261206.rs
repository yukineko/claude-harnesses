#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06): tdd proof `counts` are parsed only from libtest
//! `test result:` lines, so a pytest-based task records
//! `counts.determined=false` and condukt's merge-proof contract refuses the
//! merge (observed on weakening-impl: GREEN output
//! `319 passed, 2 skipped, 2552 deselected, 13 subtests passed in 170.09s`).
//!
//! Public surface: `tdd` is a binary-only crate (`evidence::parse_test_log` is
//! not reachable from an integration test), so the counts are observed through
//! the CLI: `tdd red --task t --cmd "sh run.sh"` runs a stub that prints the
//! log under test and exits 1, and the recorded `.tdd/t.red.json` `counts`
//! object `{determined, passed, failed, reason}` is read back.
//!
//! Decisions documented here:
//! * `N subtests passed` does NOT count toward `passed`: `passed` is the
//!   main pytest tally (319), subtests are sub-cases of already-counted tests.
//! * `error(s)` count as failures (`failed`), as does `failed`.
//! * `no tests ran` is determined with 0 passed / 0 failed (the run itself is
//!   judged elsewhere; the count is a fact).
//! * Anything undeterminable (no summary, garbage, conflicting pytest
//!   summaries, libtest + pytest mixed) is `determined=false`, fail-closed.
//!
//! DOES NOT PROVE: that real pytest emits exactly these lines (stubs echo
//! them; pytest is not run), nor per-test names.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(cwd: &Path, args: &[&str]) {
    let o = harness_core::git_env::scrub(&mut Command::new("git"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Run `tdd red` over a stub that prints `log` and exits 1; return `counts`.
fn counts_of(log: &str) -> serde_json::Value {
    let d = Dir(std::env::temp_dir().join(format!(
        "tdd-pytest-counts-red-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )));
    let _ = std::fs::remove_dir_all(&d.0);
    let home = d.0.join("home");
    let work = d.0.join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["config", "user.email", "t@example.invalid"]);
    git(&work, &["config", "user.name", "t"]);
    std::fs::write(work.join("log.txt"), log).unwrap();
    std::fs::write(work.join("run.sh"), "cat log.txt\nexit 1\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "--no-verify", "-m", "init"]);

    let out = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_tdd")))
        .args(["red", "--task", "t1", "--cmd", "sh run.sh"])
        .current_dir(&work)
        .env("HOME", &home)
        .stdin(Stdio::null())
        .output()
        .expect("tdd runs");
    assert_eq!(
        out.status.code(),
        Some(0),
        "control: RED recorded; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(work.join(".tdd/t1.red.json")).expect("red proof written");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["counts"].clone()
}

fn assert_counts(log: &str, passed: u64, failed: u64) {
    let c = counts_of(log);
    assert_eq!(c["determined"], serde_json::json!(true), "log {log:?}: {c}");
    assert_eq!(c["passed"], serde_json::json!(passed), "log {log:?}: {c}");
    assert_eq!(c["failed"], serde_json::json!(failed), "log {log:?}: {c}");
}

fn assert_undetermined(log: &str) {
    let c = counts_of(log);
    assert_eq!(
        c["determined"],
        serde_json::json!(false),
        "log {log:?} must be undetermined: {c}"
    );
}

const WEAKENING: &str =
    "319 passed, 2 skipped, 2552 deselected, 13 subtests passed in 170.09s (0:02:50)";
const WITH_FAILS: &str =
    "3 failed, 316 passed, 2 skipped, 2552 deselected, 13 subtests passed in 228.43s (0:03:48)";

fn banner(s: &str) -> String {
    format!("===== {s} =====")
}

// Ruling 2026-12-06 (AskUserQuestion answer "-rA でテストごとに照合 (推奨)"):
// pytest proofs must use -rA. A pytest log whose short-summary entries are
// missing, or do not match its final tally line, has undetermined counts. So
// each determined case below carries a realistic `short test summary info`
// section matching its tally, and a sibling assertion checks the bare
// final-line version of the same log is determined=false.

/// A realistic `-rA` log: PASSED / SKIPPED / FAILED / ERROR entries in a
/// short-summary section, then the tally line wrapped in a banner.
fn ra_log(passed: usize, failed: usize, errors: usize, skipped: usize, tally: &str) -> String {
    let mut s = String::from("==== test session starts ====\ncollected items\n\n");
    s.push_str(
        "=========================== short test summary info ============================\n",
    );
    for i in 0..passed {
        s.push_str(&format!("PASSED tests/test_x.py::test_p{i}\n"));
    }
    for i in 0..skipped {
        s.push_str(&format!(
            "SKIPPED [1] tests/test_x.py:{}: not applicable\n",
            i + 1
        ));
    }
    for i in 0..failed {
        s.push_str(&format!(
            "FAILED tests/test_x.py::test_f{i} - AssertionError: boom\n"
        ));
    }
    for i in 0..errors {
        s.push_str(&format!(
            "ERROR tests/test_x.py::test_e{i} - RuntimeError: setup\n"
        ));
    }
    s.push_str(&banner(tally));
    s.push('\n');
    s
}

#[test]
fn pytest_all_passed_with_subtests_and_deselected() {
    assert_counts(&ra_log(319, 0, 0, 2, WEAKENING), 319, 0);
    assert_undetermined(WEAKENING);
}

#[test]
fn pytest_failed_and_passed_mixed() {
    assert_counts(&ra_log(316, 3, 0, 2, WITH_FAILS), 316, 3);
    assert_undetermined(WITH_FAILS);
}

#[test]
fn pytest_one_failed_fifteen_passed() {
    let t = "1 failed, 15 passed in 5.85s";
    assert_counts(&ra_log(15, 1, 0, 0, t), 15, 1);
    assert_undetermined(t);
}

#[test]
fn pytest_five_passed() {
    let t = "5 passed in 0.10s";
    assert_counts(&ra_log(5, 0, 0, 0, t), 5, 0);
    assert_undetermined(t);
}

#[test]
fn pytest_banner_wrapped_lines() {
    assert_counts(&ra_log(319, 0, 0, 2, WEAKENING), 319, 0);
    assert_counts(&ra_log(316, 3, 0, 2, WITH_FAILS), 316, 3);
    assert_counts(&ra_log(15, 1, 0, 0, "1 failed, 15 passed in 5.85s"), 15, 1);
    assert_counts(&ra_log(5, 0, 0, 0, "5 passed in 0.10s"), 5, 0);
    // Bare banner-wrapped final lines, no short summary: undetermined.
    assert_undetermined(&banner(WEAKENING));
    assert_undetermined(&banner(WITH_FAILS));
    assert_undetermined(&banner("1 failed, 15 passed in 5.85s"));
    assert_undetermined(&banner("5 passed in 0.10s"));
}

#[test]
fn pytest_banner_with_preceding_session_output() {
    let head = "==== test session starts ====\ncollected 5 items\n\n.....\n\n";
    let log = format!("{head}{}", ra_log(5, 0, 0, 0, "5 passed in 0.10s"));
    assert_counts(&log, 5, 0);
    let bare = format!("{head}{}\n", banner("5 passed in 0.10s"));
    assert_undetermined(&bare);
}

#[test]
fn pytest_errors_count_as_failures() {
    assert_counts(&ra_log(0, 0, 2, 0, "2 errors in 0.5s"), 0, 2);
    assert_counts(&ra_log(0, 1, 1, 0, "1 failed, 1 error in 1s"), 0, 2);
    assert_undetermined("2 errors in 0.5s");
    assert_undetermined("1 failed, 1 error in 1s");
}

#[test]
fn pytest_no_tests_ran_is_determined_zero() {
    assert_counts("no tests ran in 0.01s", 0, 0);
}

#[test]
fn truncated_pytest_output_without_summary_is_undetermined() {
    assert_undetermined("==== test session starts ====\ncollected 319 items\n\n....F...");
}

#[test]
fn garbage_is_undetermined() {
    assert_undetermined("lorem ipsum 12 apples in 3 baskets\n\u{1b}[31m???\n");
}

#[test]
fn conflicting_pytest_summaries_are_undetermined() {
    let log = format!(
        "{}\n{}\n",
        banner("5 passed in 0.10s"),
        banner("1 failed, 15 passed in 5.85s")
    );
    assert_undetermined(&log);
}

#[test]
fn libtest_plus_pytest_in_one_log_is_undetermined() {
    let log = format!(
        "running 1 test\ntest a ... ok\n\n\
         test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in 0.00s\n{}\n",
        banner("5 passed in 0.10s")
    );
    assert_undetermined(&log);
}

#[test]
fn libtest_regression_guard_stays_determined() {
    let c = counts_of(
        "running 1 test\ntest a ... ok\n\n\
         test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in 0.00s\n",
    );
    assert_eq!(c["determined"], serde_json::json!(true), "{c}");
    assert_eq!(c["passed"], serde_json::json!(1), "{c}");
    assert_eq!(c["failed"], serde_json::json!(0), "{c}");
}
