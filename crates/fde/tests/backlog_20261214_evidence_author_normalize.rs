// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 2026-12-14 (fde stage 3 review finding Q3b): `fde evidence green
//! --author` compares with the RED author by exact string
//! (`r.author.as_deref() == Some(a)` in evidence.rs), so an author differing
//! only by case or surrounding whitespace is accepted as a "different" author,
//! defeating the author != implementer rule. Expected: such a GREEN is refused
//! exactly like an identical author (exit 1, nothing recorded).
//!
//! Modelled on `stage3_p10_evidence_author.rs` (same setup).
//! Run: `cargo test -p fde --test backlog_20261214_evidence_author_normalize`.

mod common;

use std::fs;
use std::process::Output;

use common::{code, show, snapshot_files, stderr, Engagement};

fn assert_code(out: &Output, want: i32, what: &str) {
    let err = stderr(out);
    assert!(
        !err.contains("unexpected argument") && !err.contains("Usage:"),
        "clap usage error, not a domain result: {}",
        show(out)
    );
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

fn ev(e: &Engagement, kind: &str, cmd: &str, author: &str) -> Output {
    e.fde(&["evidence", kind, "--req", "R1", "--cmd", cmd, "--author", author])
}

fn setup() -> (Engagement, std::path::PathBuf, String) {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    (e, flag, cmd)
}

fn ledger_text(e: &Engagement) -> String {
    snapshot_files(&e.state.path)
        .into_iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n == "evidence.json"))
        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// RED by `red_author`, then GREEN by `green_author`: must be refused.
fn green_must_be_refused(red_author: &str, green_author: &str) {
    let (e, flag, cmd) = setup();
    assert_code(&ev(&e, "red", &cmd, red_author), 0, "RED with author");
    fs::write(&flag, "").unwrap();
    let before = ledger_text(&e);
    let out = ev(&e, "green", &cmd, green_author);
    assert_code(&out, 1, "GREEN by the same author modulo case/whitespace");
    assert_eq!(ledger_text(&e), before, "nothing may be recorded");
    assert!(!ledger_text(&e).contains("\"green\""), "no green row");
}

#[test]
fn control_identical_author_is_refused() {
    green_must_be_refused("agent-a", "agent-a");
}

#[test]
#[ignore = "RED(307fb4d5): backlog 307fb4d5"]
fn green_author_with_trailing_space_is_refused() {
    green_must_be_refused("agent-a", "agent-a ");
}

#[test]
#[ignore = "RED(307fb4d5): backlog 307fb4d5"]
fn green_author_with_leading_space_is_refused() {
    green_must_be_refused("agent-a", " agent-a");
}

#[test]
#[ignore = "RED(307fb4d5): backlog 307fb4d5"]
fn green_author_differing_by_case_is_refused() {
    green_must_be_refused("agent-a", "Agent-A");
}

#[test]
#[ignore = "RED(307fb4d5): backlog 307fb4d5"]
fn red_author_with_surrounding_space_vs_clean_green_is_refused() {
    green_must_be_refused(" agent-a ", "agent-a");
}
