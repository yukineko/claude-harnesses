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

use common::{code, show, snapshot_files, stderr, Engagement};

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

fn refused_with(red: &str, green: &str) {
    let (e, flag, cmd) = setup();
    red_with(&e, &cmd, red);
    fs::write(&flag, "").unwrap();
    let before = ledger_text(&e);
    let out = ev(&e, "green", "R1", &cmd, Some(green));
    assert_code(&out, 1, "GREEN by the RED author (whitespace variant)");
    assert_eq!(ledger_text(&e), before, "nothing may be recorded");
    assert!(!ledger_text(&e).contains("\"green\""), "no green row");
}

#[test]
fn fix1_green_author_with_surrounding_spaces_is_still_the_red_author() {
    refused_with("agent-a", " agent-a ");
}

#[test]
fn fix1_green_author_with_leading_space_is_still_the_red_author() {
    refused_with("agent-a", " agent-a");
}

#[test]
fn fix1_green_author_with_trailing_space_is_still_the_red_author() {
    refused_with("agent-a", "agent-a ");
}

#[test]
fn fix1_red_author_with_spaces_green_exact_is_still_the_red_author() {
    refused_with(" agent-a ", "agent-a");
}
