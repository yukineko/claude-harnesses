// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 11 (DESIGN-fde-stage3-flow-integration D1/D-6): fde's
//! evidence ledger is the only record; tdd is an engine fde refers to.
//!
//! Contract (decided by the coordinator, AI judgment, recorded here as the
//! test header; not a measured fact):
//! - `fde evidence green --req R --cmd CMD --tdd-task TASK` (optional flag,
//!   green-only; fde-t16 R4 rejects it on red/pass with exit 1): after CMD passes
//!   and before recording, fde runs `tdd oracle --task TASK` in the target
//!   root (tdd resolved via `harness_core::plugin_bin::resolve`: plugin
//!   cache first, then PATH).
//!   - tdd exit 0   -> GREEN recorded, row carries `tdd_task: TASK`.
//!   - tdd exit 1   -> fde exit 1, nothing recorded.
//!   - tdd exit 2, tdd missing, any other nonzero / abnormal end (signal)
//!     -> fde exit 2, nothing recorded (undeterminable resolves restrictive).
//!   - without the flag: unchanged, tdd is never called.
//! - `fde report` shows `tdd: <TASK>` for rows that carry it.
//!
//! The tests use a stub `tdd` on PATH that logs argv and cwd and exits as
//! scripted. HOME is redirected to an empty temp dir so the real plugin
//! cache (which holds a real tdd) cannot shadow the stub.
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//! Run: `cargo test -p fde --test stage3_p11_tdd_task`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::{code, run_fde_with_env, show, snapshot_files, stderr, stdout, Engagement, TempPlace};

fn not_usage_error(out: &Output) {
    let err = stderr(out);
    assert!(
        !err.contains("unexpected argument") && !err.contains("Usage:"),
        "clap usage error, not a domain result: {}",
        show(out)
    );
}

fn assert_code(out: &Output, want: i32, what: &str) {
    not_usage_error(out);
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

/// Engagement + flag-file command + stub-tdd environment.
struct Fixture {
    e: Engagement,
    flag: PathBuf,
    cmd: String,
    stub_dir: TempPlace,
    home: TempPlace,
}

impl Fixture {
    /// `stub_script`: Some(body after the logging prologue) installs a stub
    /// tdd; None installs no tdd at all (missing binary).
    fn new(stub_body: Option<&str>) -> Self {
        let e = Engagement::ratified(&[("R1", "first")]);
        let flag = e.spec_dir.path.join("flag");
        let cmd = format!("test -f {}", flag.to_str().unwrap());
        let stub_dir = TempPlace::new("fde-stubtdd-");
        let home = TempPlace::new("fde-home-");
        if let Some(body) = stub_body {
            let script = format!(
                "#!/bin/sh\n\
                 d=\"$(dirname \"$0\")\"\n\
                 echo \"ARGV:$*\" >> \"$d/tdd.log\"\n\
                 echo \"CWD:$(pwd -P)\" >> \"$d/tdd.log\"\n\
                 {body}\n"
            );
            let p = stub_dir.path.join("tdd");
            fs::write(&p, script).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        Fixture {
            e,
            flag,
            cmd,
            stub_dir,
            home,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        // The stub dir goes first; system dirs stay so `test`/`git`/`sh` work.
        let path = format!("{}:/usr/bin:/bin", self.stub_dir.path.display());
        run_fde_with_env(
            self.e.root(),
            &self.e.state.path,
            args,
            &[("PATH", Path::new(&path)), ("HOME", &self.home.path)],
        )
    }

    fn ev(&self, kind: &str, task: Option<&str>) -> Output {
        let mut args = vec!["evidence", kind, "--req", "R1", "--cmd", &self.cmd];
        if let Some(t) = task {
            args.push("--tdd-task");
            args.push(t);
        }
        self.run(&args)
    }

    fn red(&self) {
        assert_code(&self.ev("red", None), 0, "RED setup");
    }

    fn make_green_pass(&self) {
        fs::write(&self.flag, "").unwrap();
    }

    fn tdd_log(&self) -> String {
        fs::read_to_string(self.stub_dir.path.join("tdd.log")).unwrap_or_default()
    }

    fn ledger(&self) -> String {
        snapshot_files(&self.e.state.path)
            .into_iter()
            .filter(|(p, _)| p.file_name().is_some_and(|n| n == "evidence.json"))
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[test]
fn tdd_exit_0_records_green_with_tdd_task_and_runs_oracle_in_root() {
    let f = Fixture::new(Some("exit 0"));
    f.red();
    f.make_green_pass();
    let out = f.ev("green", Some("T-42"));
    assert_code(&out, 0, "GREEN with tdd oracle exit 0");
    let log = f.tdd_log();
    assert!(
        log.lines().any(|l| l == "ARGV:oracle --task T-42"),
        "tdd must be called as `tdd oracle --task T-42`:\n{log}"
    );
    let root = fs::canonicalize(f.e.root()).unwrap();
    assert!(
        log.lines().any(|l| l == format!("CWD:{}", root.display())),
        "tdd must run in the target root {}:\n{log}",
        root.display()
    );
    let l = f.ledger();
    assert!(
        l.contains("\"tdd_task\":\"T-42\"") || l.contains("\"tdd_task\": \"T-42\""),
        "ledger row must store tdd_task:\n{l}"
    );
    assert!(l.contains("green"), "GREEN row recorded:\n{l}");
}

#[test]
fn tdd_exit_1_refuses_green_and_records_nothing() {
    let f = Fixture::new(Some("exit 1"));
    f.red();
    f.make_green_pass();
    let before = f.ledger();
    let out = f.ev("green", Some("T-1"));
    assert_code(&out, 1, "tdd oracle exit 1");
    assert!(
        f.tdd_log().contains("ARGV:oracle --task T-1"),
        "tdd must have been consulted:\n{}",
        f.tdd_log()
    );
    assert_eq!(f.ledger(), before, "nothing may be recorded");
}

#[test]
fn tdd_exit_2_is_undeterminable_exit_2_and_records_nothing() {
    let f = Fixture::new(Some("exit 2"));
    f.red();
    f.make_green_pass();
    let before = f.ledger();
    let out = f.ev("green", Some("T-1"));
    assert_code(&out, 2, "tdd oracle exit 2");
    assert!(
        f.tdd_log().contains("ARGV:oracle --task T-1"),
        "tdd must have been consulted (else exit 2 is a stray usage error):\n{}",
        f.tdd_log()
    );
    assert_eq!(f.ledger(), before, "nothing may be recorded");
}

#[test]
fn tdd_other_nonzero_exit_is_exit_2_and_records_nothing() {
    let f = Fixture::new(Some("exit 7"));
    f.red();
    f.make_green_pass();
    let before = f.ledger();
    let out = f.ev("green", Some("T-1"));
    assert_code(&out, 2, "tdd oracle exit 7");
    assert!(f.tdd_log().contains("ARGV:oracle --task T-1"));
    assert_eq!(f.ledger(), before, "nothing may be recorded");
}

#[test]
fn tdd_killed_by_signal_is_exit_2_and_records_nothing() {
    let f = Fixture::new(Some("kill -9 $$"));
    f.red();
    f.make_green_pass();
    let before = f.ledger();
    let out = f.ev("green", Some("T-1"));
    assert_code(&out, 2, "tdd oracle killed by signal");
    assert!(f.tdd_log().contains("ARGV:oracle --task T-1"));
    assert_eq!(f.ledger(), before, "nothing may be recorded");
}

#[test]
fn missing_tdd_binary_is_exit_2_and_records_nothing() {
    let f = Fixture::new(None);
    f.red();
    f.make_green_pass();
    let before = f.ledger();
    let out = f.ev("green", Some("T-1"));
    assert_code(&out, 2, "tdd binary missing");
    assert!(
        stderr(&out).to_lowercase().contains("tdd"),
        "stderr must name tdd: {}",
        show(&out)
    );
    assert_eq!(f.ledger(), before, "nothing may be recorded");
}

#[test]
fn failing_cmd_does_not_consult_tdd() {
    // CMD fails (flag absent): the GREEN is refused by the existing rule and
    // tdd is not consulted (it runs only after CMD passes).
    let f = Fixture::new(Some("exit 0"));
    f.red();
    let out = f.ev("green", Some("T-1"));
    not_usage_error(&out);
    assert_ne!(
        code(&out),
        Some(0),
        "GREEN of a failing cmd: {}",
        show(&out)
    );
    assert!(
        !f.tdd_log().contains("ARGV:"),
        "tdd must not run when CMD fails:\n{}",
        f.tdd_log()
    );
}

#[test]
fn green_without_flag_never_calls_tdd_and_stores_no_tdd_task() {
    let f = Fixture::new(Some("exit 1"));
    f.red();
    f.make_green_pass();
    let out = f.ev("green", None);
    assert_code(&out, 0, "GREEN without --tdd-task");
    assert!(
        !f.tdd_log().contains("ARGV:"),
        "tdd must not be called without the flag:\n{}",
        f.tdd_log()
    );
    assert!(
        !f.ledger().contains("tdd_task"),
        "no tdd_task may be invented:\n{}",
        f.ledger()
    );
}

#[test]
fn red_with_tdd_task_is_rejected_and_does_not_call_tdd() {
    // fde-t16 R4 (intentional change): --tdd-task is green-only; red rejects it.
    let f = Fixture::new(Some("exit 1"));
    let out = f.ev("red", Some("T-9"));
    assert_code(&out, 1, "RED with --tdd-task rejected");
    assert!(
        !f.tdd_log().contains("ARGV:"),
        "tdd must not be called on red:\n{}",
        f.tdd_log()
    );
}

#[test]
fn report_shows_tdd_task_line() {
    let f = Fixture::new(Some("exit 0"));
    f.red();
    f.make_green_pass();
    assert_code(&f.ev("green", Some("T-42")), 0, "GREEN with tdd");
    let r = f.run(&["report"]);
    not_usage_error(&r);
    let text = stdout(&r);
    assert!(
        text.lines().any(|l| l.contains("tdd: T-42")),
        "report must show `tdd: T-42`:\n{text}"
    );
}

#[test]
fn report_without_tdd_task_has_no_tdd_line() {
    let f = Fixture::new(Some("exit 0"));
    f.red();
    f.make_green_pass();
    assert_code(&f.ev("green", None), 0, "GREEN without tdd");
    let r = f.run(&["report"]);
    not_usage_error(&r);
    let text = stdout(&r);
    assert!(
        !text.lines().any(|l| l.contains("tdd:")),
        "no tdd line for rows without tdd_task:\n{text}"
    );
}
