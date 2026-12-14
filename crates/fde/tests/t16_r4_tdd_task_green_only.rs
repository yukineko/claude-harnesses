// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t16 R4 / A4: `--tdd-task` is meaningful only on `green`. On `pass` and
//! `red` it is rejected (exit 1) BEFORE CMD runs, with nothing recorded, and
//! stderr names `--tdd-task` and `green`. `green --tdd-task` is unchanged
//! (covered by stage3_p11_tdd_task.rs).
//!
//! CMD is a marker-file creator inside the target root, so "CMD did not run"
//! is observable as "the marker does not exist". Controls (no flag) prove the
//! marker really is creatable in this environment, so the absence checks are
//! not vacuous.
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//! Run: `cargo test -p fde --test t16_r4_tdd_task_green_only`.

mod common;

use std::path::PathBuf;
use std::process::Output;

use common::{code, show, snapshot_files, stderr, Engagement};

struct Fx {
    e: Engagement,
    marker: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let e = Engagement::ratified(&[("R1", "first")]);
        let marker = e.root().join("t16-r4-marker");
        Fx { e, marker }
    }

    /// CMD that creates the marker; `fail` makes it exit 1 (a valid RED).
    fn cmd(&self, fail: bool) -> String {
        let m = self.marker.to_str().unwrap();
        if fail {
            format!("touch {m} && exit 1")
        } else {
            format!("touch {m}")
        }
    }

    fn ev(&self, kind: &str, task: Option<&str>) -> Output {
        let cmd = self.cmd(kind == "red");
        let mut args = vec!["evidence", kind, "--req", "R1", "--cmd", &cmd];
        if let Some(t) = task {
            args.push("--tdd-task");
            args.push(t);
        }
        self.e.fde(&args)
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

fn assert_rejected(kind: &str, task: &str) {
    let f = Fx::new();
    let before = f.ledger();
    let out = f.ev(kind, Some(task));
    let err = stderr(&out);
    assert_eq!(
        code(&out),
        Some(1),
        "{kind} --tdd-task {task:?}: {}",
        show(&out)
    );
    assert!(
        !err.contains("unexpected argument") && !err.contains("Usage:"),
        "must be a domain rejection, not a clap usage error: {}",
        show(&out)
    );
    assert!(
        err.contains("--tdd-task") && err.contains("green"),
        "stderr must name `--tdd-task` and `green`: {}",
        show(&out)
    );
    assert_eq!(f.ledger(), before, "nothing may be recorded");
    assert!(
        !f.marker.exists(),
        "CMD must not have run (marker exists) for {kind} --tdd-task {task:?}"
    );
}

#[test]
fn pass_with_tdd_task_is_rejected_before_cmd_runs() {
    assert_rejected("pass", "T");
}

#[test]
fn red_with_tdd_task_is_rejected_before_cmd_runs() {
    assert_rejected("red", "T");
}

#[test]
fn pass_with_empty_tdd_task_is_rejected_before_cmd_runs() {
    assert_rejected("pass", "");
}

#[test]
fn red_with_empty_tdd_task_is_rejected_before_cmd_runs() {
    assert_rejected("red", "");
}

#[test]
fn control_pass_without_flag_runs_cmd_and_records() {
    // Makes the "marker absent" checks above non-vacuous.
    let f = Fx::new();
    let before = f.ledger();
    let out = f.ev("pass", None);
    assert_eq!(code(&out), Some(0), "pass without flag: {}", show(&out));
    assert!(f.marker.exists(), "CMD must create the marker here");
    assert_ne!(f.ledger(), before, "a record must be added");
}

#[test]
fn control_red_without_flag_runs_cmd_and_records() {
    let f = Fx::new();
    let before = f.ledger();
    let out = f.ev("red", None);
    assert_eq!(code(&out), Some(0), "red without flag: {}", show(&out));
    assert!(f.marker.exists(), "CMD must create the marker here");
    assert_ne!(f.ledger(), before, "a record must be added");
}
