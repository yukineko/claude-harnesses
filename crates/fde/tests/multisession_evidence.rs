// Integration-test file: unwrap/expect/panic are intended (workspace lints are production-only).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! R3 (fde-multisession): holder-only `fde evidence`.
//!
//! Every command here sets CLAUDE_CODE_SESSION_ID explicitly, or removes it
//! explicitly (A2: tests never inherit it). Claims are taken through the real
//! `fde run claim` (R1); the "claims file cannot be read" case instead plants a
//! directory at `claims.json` (A1: `<state>/targets/<key>/claims.json`), which
//! is unreadable whatever the file format turns out to be.
//!
//! The CMD of every evidence call touches a marker file; a refused session must
//! never run its CMD ("the check runs before the evidence CMD"), so the marker
//! must be absent after a refusal, and the ledger bytes must be unchanged.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{code, fde_bin, show, stderr, stdout, Engagement, TempPlace};

const VAR: &str = "CLAUDE_CODE_SESSION_ID";

/// Run fde in the target root with an explicit session id (`Some`) or with the
/// variable explicitly removed (`None`). `markers` is exported as
/// CARGO_TARGET_DIR for the CMD.
fn fde_as(e: &Engagement, session: Option<&str>, markers: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .args(args)
        .env("FDE_STATE_DIR", &e.state.path)
        .env("CARGO_TARGET_DIR", markers);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    match session {
        Some(s) => c.env(VAR, s),
        None => c.env_remove(VAR),
    };
    c.output().expect("spawn fde")
}

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = common::parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn ledger_bytes(e: &Engagement) -> Option<Vec<u8>> {
    fs::read(key_dir(e).join("evidence.json")).ok()
}

/// CMD: touch the marker, then fail (RED) or pass.
fn cmd(fail: bool) -> String {
    format!(
        "touch \"$CARGO_TARGET_DIR/ran\"; exit {}",
        if fail { 1 } else { 0 }
    )
}

fn ran(markers: &Path) -> bool {
    markers.join("ran").exists()
}

fn clear(markers: &Path) {
    let _ = fs::remove_file(markers.join("ran"));
}

fn claim(e: &Engagement, session: &str, req: &str, m: &Path) {
    let out = fde_as(e, Some(session), m, &["run", "claim", "--req", req]);
    assert_eq!(
        code(&out),
        Some(0),
        "premise: {session} must be able to claim {req}: {}",
        show(&out)
    );
}

fn evidence(e: &Engagement, session: Option<&str>, kind: &str, req: &str, m: &Path) -> Output {
    let c = cmd(kind == "red");
    fde_as(
        e,
        session,
        m,
        &["evidence", kind, "--req", req, "--cmd", &c],
    )
}

fn assert_refused_untouched(
    e: &Engagement,
    out: &Output,
    want_code: i32,
    before: &Option<Vec<u8>>,
    m: &Path,
    what: &str,
) {
    assert_eq!(
        code(out),
        Some(want_code),
        "{what}: exit code: {}",
        show(out)
    );
    assert_eq!(
        &ledger_bytes(e),
        before,
        "{what}: nothing may be recorded: {}",
        show(out)
    );
    assert!(!ran(m), "{what}: the refused CMD must never run");
}

#[test]
fn other_session_evidence_on_a_claimed_requirement_is_refused_and_names_the_holder() {
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);
    let m = TempPlace::new("fde-r3-markers-");
    claim(&e, "sess-a", "R1", &m.path);
    clear(&m.path);

    for kind in ["red", "pass"] {
        let before = ledger_bytes(&e);
        let out = evidence(&e, Some("sess-b"), kind, "R1", &m.path);
        assert_refused_untouched(&e, &out, 1, &before, &m.path, kind);
        let text = format!("{}{}", stdout(&out), stderr(&out));
        assert!(
            text.contains("sess-a"),
            "{kind}: the refusal must name the holder sess-a: {text}"
        );
    }
}

#[test]
fn other_session_green_on_a_claimed_requirement_is_refused() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let m = TempPlace::new("fde-r3-markers-");
    claim(&e, "sess-a", "R1", &m.path);
    let red = evidence(&e, Some("sess-a"), "red", "R1", &m.path);
    assert_eq!(
        code(&red),
        Some(0),
        "premise: holder RED records: {}",
        show(&red)
    );
    clear(&m.path);

    let before = ledger_bytes(&e);
    let out = evidence(&e, Some("sess-b"), "green", "R1", &m.path);
    assert_refused_untouched(&e, &out, 1, &before, &m.path, "green by non-holder");
}

#[test]
fn holder_evidence_records_and_runs_its_cmd() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let m = TempPlace::new("fde-r3-markers-");
    claim(&e, "sess-a", "R1", &m.path);
    let before = ledger_bytes(&e);

    let out = evidence(&e, Some("sess-a"), "red", "R1", &m.path);
    assert_eq!(
        code(&out),
        Some(0),
        "holder RED must record: {}",
        show(&out)
    );
    assert!(ran(&m.path), "the holder's CMD must run");
    assert_ne!(
        ledger_bytes(&e),
        before,
        "the holder's RED must be recorded"
    );
}

#[test]
fn unclaimed_requirement_still_records_for_any_session_when_another_is_claimed() {
    // A5: evidence on an unclaimed requirement in a target that has claims records.
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);
    let m = TempPlace::new("fde-r3-markers-");
    claim(&e, "sess-a", "R1", &m.path);
    clear(&m.path);
    let before = ledger_bytes(&e);

    let out = evidence(&e, Some("sess-b"), "red", "R2", &m.path);
    assert_eq!(
        code(&out),
        Some(0),
        "unclaimed R2 must record: {}",
        show(&out)
    );
    assert!(ran(&m.path), "CMD of the unclaimed requirement must run");
    assert_ne!(ledger_bytes(&e), before, "R2 RED must be recorded");
}

#[test]
fn blank_or_missing_session_id_with_claims_present_exits_2_and_records_nothing() {
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);
    let m = TempPlace::new("fde-r3-markers-");
    claim(&e, "sess-a", "R1", &m.path);
    clear(&m.path);

    // missing: variable explicitly removed
    let before = ledger_bytes(&e);
    let out = evidence(&e, None, "red", "R1", &m.path);
    assert_refused_untouched(&e, &out, 2, &before, &m.path, "session id removed");

    // blank and whitespace-only
    for blank in ["", "   "] {
        let out = evidence(&e, Some(blank), "red", "R1", &m.path);
        assert_refused_untouched(&e, &out, 2, &before, &m.path, "blank session id");
    }
}

#[test]
fn unreadable_claims_file_exits_2_and_records_nothing() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let m = TempPlace::new("fde-r3-markers-");
    // A directory where claims.json should be: present, but cannot be read as a file.
    fs::create_dir_all(key_dir(&e).join("claims.json")).unwrap();
    let before = ledger_bytes(&e);

    let out = evidence(&e, Some("sess-a"), "red", "R1", &m.path);
    assert_refused_untouched(&e, &out, 2, &before, &m.path, "unreadable claims file");
}

#[test]
fn no_claims_anywhere_records_exactly_as_before_without_a_session_id() {
    // A5: no claims file => no session id needed; single-session runs unchanged.
    let e = Engagement::ratified(&[("R1", "first")]);
    let m = TempPlace::new("fde-r3-markers-");
    assert!(
        !key_dir(&e).join("claims.json").exists(),
        "premise: no claims file exists"
    );
    let before = ledger_bytes(&e);

    let out = evidence(&e, None, "red", "R1", &m.path);
    assert_eq!(
        code(&out),
        Some(0),
        "no claims => records without a session id: {}",
        show(&out)
    );
    assert!(ran(&m.path), "CMD must run");
    assert_ne!(ledger_bytes(&e), before, "RED must be recorded");
}
