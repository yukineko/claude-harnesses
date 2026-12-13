// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 10 (DESIGN-fde-stage3-flow-integration D1/D-6): the "test
//! author != implementer" rule moves into fde's evidence ledger.
//! `fde evidence red|green|pass` gain `--author <ID>`; the ledger row stores
//! `author`; a GREEN whose author equals the RED author (same requirement,
//! same cmd, current epoch) is refused (exit 1, nothing recorded).
//! `--author` is optional for now; `fde report` makes the gap visible with an
//! "author: unknown" line. Empty `--author` is undeterminable (exit 2).
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//! Run: `cargo test -p fde --test stage3_p10_evidence_author`.

mod common;

use std::fs;
use std::process::Output;

use common::{code, show, snapshot_files, stderr, stdout, Engagement};

/// Fail the test if the CLI rejected the invocation as a clap usage error:
/// such an exit (2) must never be mistaken for a domain exit code.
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

fn ev(e: &Engagement, kind: &str, req: &str, cmd: &str, author: Option<&str>) -> Output {
    let mut args = vec!["evidence", kind, "--req", req, "--cmd", cmd];
    if let Some(a) = author {
        args.push("--author");
        args.push(a);
    }
    e.fde(&args)
}

/// Engagement + a flag-file command (`test -f flag`, flag initially absent).
fn setup() -> (Engagement, std::path::PathBuf, String) {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    (e, flag, cmd)
}

/// Concatenated text of every evidence.json under the state dir.
fn ledger_text(e: &Engagement) -> String {
    snapshot_files(&e.state.path)
        .into_iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n == "evidence.json"))
        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn red_with(e: &Engagement, cmd: &str, author: &str) {
    assert_code(&ev(e, "red", "R1", cmd, Some(author)), 0, "RED with author");
}

#[test]
fn red_with_author_records_author_in_ledger() {
    let (e, _flag, cmd) = setup();
    red_with(&e, &cmd, "alice-test");
    let l = ledger_text(&e);
    assert!(
        l.contains("\"author\":\"alice-test\"") || l.contains("\"author\": \"alice-test\""),
        "ledger row must store author:\n{l}"
    );
}

#[test]
fn green_with_same_author_as_red_is_refused_and_not_recorded() {
    let (e, flag, cmd) = setup();
    red_with(&e, &cmd, "alice");
    fs::write(&flag, "").unwrap();
    let before = ledger_text(&e);
    let out = ev(&e, "green", "R1", &cmd, Some("alice"));
    assert_code(&out, 1, "GREEN by the RED author");
    let err = stderr(&out).to_lowercase();
    assert!(
        err.contains("author") && err.contains("differ"),
        "stderr must say the GREEN author must differ from the RED author: {}",
        show(&out)
    );
    assert_eq!(ledger_text(&e), before, "nothing may be recorded");
    assert!(!ledger_text(&e).contains("\"green\""), "no green row");
}

#[test]
fn green_with_different_author_is_recorded_with_author() {
    let (e, flag, cmd) = setup();
    red_with(&e, &cmd, "alice");
    fs::write(&flag, "").unwrap();
    let out = ev(&e, "green", "R1", &cmd, Some("bob"));
    assert_code(&out, 0, "GREEN by a different author");
    let l = ledger_text(&e);
    assert!(
        l.contains("\"author\":\"bob\"") || l.contains("\"author\": \"bob\""),
        "green row must contain author bob:\n{l}"
    );
}

#[test]
fn green_without_author_after_red_with_author_is_recorded_and_report_says_unknown() {
    let (e, flag, cmd) = setup();
    red_with(&e, &cmd, "alice");
    fs::write(&flag, "").unwrap();
    let out = ev(&e, "green", "R1", &cmd, None);
    assert_code(&out, 0, "GREEN without --author (optional for now)");
    let r = e.fde(&["report"]);
    not_usage_error(&r);
    let text = stdout(&r);
    assert!(
        text.lines().any(|l| l.contains("author: unknown")),
        "report must mark the missing author with 'author: unknown':\n{text}"
    );
}

#[test]
fn empty_author_is_exit_2_and_nothing_recorded() {
    let (e, _flag, cmd) = setup();
    for bad in ["", "   "] {
        let before = ledger_text(&e);
        let out = ev(&e, "red", "R1", &cmd, Some(bad));
        // A clap usage error is also exit 2, so require a real domain message.
        assert_code(&out, 2, "empty/whitespace --author");
        assert!(
            stderr(&out).to_lowercase().contains("author"),
            "stderr must name the author problem: {}",
            show(&out)
        );
        assert_eq!(ledger_text(&e), before, "nothing may be recorded");
    }
}

#[test]
fn legacy_rows_without_author_still_read_in_report() {
    // Old callers: no --author anywhere. The ledger has no author and the
    // report must still work (exit 0 when RED then GREEN).
    let (e, flag, cmd) = setup();
    assert_code(&ev(&e, "red", "R1", &cmd, None), 0, "legacy RED");
    fs::write(&flag, "").unwrap();
    assert_code(&ev(&e, "green", "R1", &cmd, None), 0, "legacy GREEN");
    assert!(
        !ledger_text(&e).contains("\"author\":\""),
        "no author given, none may be invented:\n{}",
        ledger_text(&e)
    );
    assert_code(&e.fde(&["report"]), 0, "report over legacy rows");
}
