#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06): per-test results for pytest proofs.
//!
//! User ruling 2026-12-06: pytest proofs must use `-rA`. tdd reads pytest's
//! short-summary lines (`PASSED <nodeid>`, `FAILED <nodeid> - <msg>`,
//! `ERROR <nodeid> - <msg>`, `SKIPPED [..] <path>:<line>: <reason>`,
//! `XFAIL <nodeid>`, `XPASS <nodeid>`) into the per-test `tests` map in the
//! same shape libtest produces (`"pass"` / `"fail"` / `"ignored"`). A pytest
//! log without these lines leaves counts undetermined.
//!
//! Observed through the CLI (tdd is binary-only): a stub prints the log under
//! test; `.tdd/t1.red.json` (`tests`, `counts`) and, for the paired GREEN,
//! `.tdd/t1.green.json` (`red_failed_tests`) are read back.
//!
//! P6 decision: when the real pytest summary is NOT the last non-empty line,
//! the run is `determined=false`. pytest always prints its final tally last;
//! text after it means the log was truncated, concatenated with other output,
//! or a test printed a look-alike line, and the two cannot be told apart.
//! Undetermined resolves to the restrictive side (CLAUDE.md section 3).
//!
//! DOES NOT PROVE: that real pytest emits exactly these lines (stubs echo
//! them; pytest is not run).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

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

fn tdd(home: &Path, work: &Path, args: &[&str]) -> std::process::Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_tdd")))
        .args(args)
        .current_dir(work)
        .env("HOME", home)
        .stdin(Stdio::null())
        .output()
        .expect("tdd runs")
}

fn setup(tag: &str, red_log: &str, green_log: &str) -> (Dir, PathBuf, PathBuf) {
    let d = Dir(std::env::temp_dir().join(format!(
        "tdd-pytest-pertest-{tag}-{}-{}",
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
    std::fs::write(work.join("red.txt"), red_log).unwrap();
    std::fs::write(work.join("green.txt"), green_log).unwrap();
    std::fs::write(
        work.join("run.sh"),
        "if [ -f impl.txt ]; then cat green.txt; exit 0; fi\ncat red.txt\nexit 1\n",
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "--no-verify", "-m", "init"]);
    (d, home, work)
}

/// Run `tdd red` over a stub that prints `log` and exits 1; return the proof.
fn red_proof(log: &str) -> Value {
    let (_d, home, work) = setup("red", log, "");
    let out = tdd(&home, &work, &["red", "--task", "t1", "--cmd", "sh run.sh"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "control: RED recorded; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(work.join(".tdd/t1.red.json")).expect("red proof written");
    serde_json::from_str(&text).unwrap()
}

fn assert_counts_undetermined(p: &Value) {
    assert_eq!(
        p["counts"]["determined"],
        json!(false),
        "must be undetermined: {}",
        p["counts"]
    );
}

fn short_summary(lines: &[&str]) -> String {
    let mut s = String::from(
        "=========================== short test summary info ============================\n",
    );
    for l in lines {
        s.push_str(l);
        s.push('\n');
    }
    s
}

const PASS_A: &str = "PASSED tests/test_x.py::test_a";
const PASS_B: &str = "PASSED tests/test_x.py::test_b";
const FAIL_C: &str = "FAILED tests/test_x.py::test_c - assert 1 == 2";

fn realistic_log(final_line: &str, with_summary: bool) -> String {
    let mut s = String::from(
        "============================= test session starts ==============================\n\
         collected 3 items\n\n\
         tests/test_x.py ..F                                                      [100%]\n\n\
         =================================== FAILURES ===================================\n\
         ___________________________________ test_c _____________________________________\n\n\
         >       assert 1 == 2\n\
         E       assert 1 == 2\n\n\
         tests/test_x.py:9: AssertionError\n",
    );
    if with_summary {
        s.push_str(&short_summary(&[PASS_A, PASS_B, FAIL_C]));
    }
    s.push_str(&format!(
        "========================= {final_line} =========================\n"
    ));
    s
}

#[test]
fn p1_ra_short_summary_fills_per_test_map_and_counts() {
    let p = red_proof(&realistic_log("1 failed, 2 passed in 0.5s", true));
    let t = &p["tests"];
    assert_eq!(
        t.as_object().map(|o| o.len()),
        Some(3),
        "tests map must hold the 3 nodeids: {t}"
    );
    assert_eq!(t["tests/test_x.py::test_a"], json!("pass"), "{t}");
    assert_eq!(t["tests/test_x.py::test_b"], json!("pass"), "{t}");
    assert_eq!(t["tests/test_x.py::test_c"], json!("fail"), "{t}");
    let c = &p["counts"];
    assert_eq!(c["determined"], json!(true), "{c}");
    assert_eq!(c["passed"], json!(2), "{c}");
    assert_eq!(c["failed"], json!(1), "{c}");
}

#[test]
fn p1b_red_failed_tests_is_the_failed_nodeid() {
    let green = "tests/test_x.py ...\nPASSED tests/test_x.py::test_a\n\
                 PASSED tests/test_x.py::test_b\nPASSED tests/test_x.py::test_c\n\
                 ========================= 3 passed in 0.4s =========================\n";
    let (_d, home, work) = setup(
        "p1b",
        &realistic_log("1 failed, 2 passed in 0.5s", true),
        green,
    );
    let red = tdd(&home, &work, &["red", "--task", "t1", "--cmd", "sh run.sh"]);
    assert_eq!(red.status.code(), Some(0), "control: RED recorded");
    std::fs::write(work.join("impl.txt"), "x").unwrap();
    let g = tdd(
        &home,
        &work,
        &["green", "--task", "t1", "--cmd", "sh run.sh"],
    );
    assert_eq!(
        g.status.code(),
        Some(0),
        "control: GREEN recorded; stderr: {}",
        String::from_utf8_lossy(&g.stderr)
    );
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(work.join(".tdd/t1.green.json")).unwrap())
            .unwrap();
    assert_eq!(
        v["red_failed_tests"],
        json!(["tests/test_x.py::test_c"]),
        "{v}"
    );
}

#[test]
fn p2_no_short_summary_is_undetermined_and_tests_not_empty_object() {
    let p = red_proof(&realistic_log("1 failed, 2 passed in 0.5s", false));
    assert_counts_undetermined(&p);
    assert_ne!(
        p["tests"],
        json!({}),
        "no per-test lines means unknown (null), never an empty map read as 'no tests'"
    );
}

#[test]
fn p3_short_summary_contradicting_final_line_is_undetermined() {
    let mut s = realistic_log("3 passed in 0.5s", false);
    // Replace the final line's section with a short summary listing only 2.
    let final_line = "========================= 3 passed in 0.5s =========================\n";
    s = s.replace(final_line, "");
    s.push_str(&short_summary(&[PASS_A, PASS_B]));
    s.push_str(final_line);
    let p = red_proof(&s);
    assert_counts_undetermined(&p);
}

#[test]
fn p4_libtest_per_test_map_survives_nested_pytest_like_line() {
    let log = "running 2 tests\n\
               test a ... ok\n\
               test b ... FAILED\n\n\
               failures:\n\n\
               ---- b stdout ----\n\
               5 passed in 0.1s\n\n\
               failures:\n    b\n\n\
               test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
               finished in 0.00s\n";
    let p = red_proof(log);
    let t = &p["tests"];
    assert_eq!(
        t.as_object().map(|o| o.len()),
        Some(2),
        "libtest per-test map must be kept (2 entries): {t}"
    );
    assert_eq!(t["a"], json!("pass"), "{t}");
    assert_eq!(t["b"], json!("fail"), "{t}");
    assert_ne!(*t, json!({}));
}

#[test]
fn p5_ansi_real_summary_plus_plain_fake_line_is_not_one_passed() {
    let esc = char::from(0x1b);
    let mut s = realistic_log("1 failed, 2 passed in 0.5s", false);
    s = s.replace(
        "========================= 1 failed, 2 passed in 0.5s =========================\n",
        "",
    );
    s.push_str(&short_summary(&[PASS_A, PASS_B, FAIL_C]));
    s.push_str(&format!(
        "{esc}[31m{esc}[1m========================= 1 failed, 2 passed in 0.5s \
         ========================={esc}[0m\n"
    ));
    // A plain look-alike line printed by a test, after the real summary.
    s.push_str("1 passed in 0.1s\n");
    let p = red_proof(&s);
    let c = &p["counts"];
    let fake_accepted = c["determined"] == json!(true) && c["passed"] == json!(1);
    assert!(
        !fake_accepted,
        "a plain `1 passed in 0.1s` line must not be taken as the tally: {c}"
    );
}

#[test]
fn p6_real_summary_not_last_non_empty_line_is_undetermined() {
    let mut s = realistic_log("1 failed, 2 passed in 0.5s", true);
    s.push_str("trailing text after the summary\n");
    let p = red_proof(&s);
    assert_counts_undetermined(&p);
}
