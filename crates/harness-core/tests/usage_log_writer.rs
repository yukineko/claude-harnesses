#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests for `harness_core::usage_log` (DESIGN-autonomous-harness S1-U1).
//!
//! Written by an independent test writer (CLAUDE.md §2(a)) against the
//! documented contract, not against the implementation.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use harness_core::usage_log::{
    day_file, record_in, session_hash, to_line, write_failures_in, Event, Kind, Outcome, Token,
    UsageError, WRITE_FAILURES_FILE,
};

fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
}

fn event(session: Option<&str>) -> Event {
    Event {
        kind: Kind::Gate,
        name: Token::new("blastguard").unwrap(),
        sub: Some(Token::new("check").unwrap()),
        outcome: Outcome::Allow,
        session: session.map(str::to_string),
        rule: None,
    }
}

fn read_lines(path: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("could not read {}: {e}", path.display()))
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn t1_successful_write_produces_one_strict_schema_line() {
    let tmp = tempfile::tempdir().unwrap();
    let now = at(2026, 12, 7, 12, 30, 0);
    let ev = event(Some("sess-raw-1"));
    let mut diag: Vec<u8> = Vec::new();

    let r = record_in(tmp.path(), &ev, now, &mut diag);
    assert!(
        r.is_ok(),
        "record_in must be Ok on a writable dir, got {r:?}"
    );

    let file = day_file(tmp.path(), now);
    let lines = read_lines(&file);
    assert_eq!(
        lines.len(),
        1,
        "exactly one line expected in {}",
        file.display()
    );

    let v: serde_json::Value = serde_json::from_str(&lines[0])
        .unwrap_or_else(|e| panic!("line is not JSON: {e}: {}", lines[0]));
    let obj = v.as_object().expect("line must be a JSON object");
    let keys: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = ["v", "ts", "kind", "name", "sub", "outcome", "session"]
        .into_iter()
        .collect();
    assert_eq!(keys, expected, "key set must be exactly the 7 schema keys");

    assert_eq!(obj["v"], serde_json::json!(1), "v must be 1");
    assert_eq!(obj["kind"], "gate");
    assert_eq!(obj["name"], "blastguard");
    assert_eq!(obj["sub"], "check");
    assert_eq!(obj["outcome"], "allow");
    let ts = obj["ts"].as_str().expect("ts must be a string");
    let parsed = DateTime::parse_from_rfc3339(ts)
        .unwrap_or_else(|e| panic!("ts {ts:?} is not RFC3339: {e}"));
    assert_eq!(parsed.with_timezone(&Utc), now, "ts must denote `now`");
    assert_eq!(
        obj["session"],
        serde_json::json!(session_hash("sess-raw-1")),
        "session must be session_hash of the raw id"
    );
}

#[test]
fn t1b_second_event_appends_not_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let now = at(2026, 12, 7, 1, 0, 0);
    let mut diag: Vec<u8> = Vec::new();
    record_in(tmp.path(), &event(None), now, &mut diag).expect("first");
    record_in(tmp.path(), &event(None), now, &mut diag).expect("second");
    let lines = read_lines(&day_file(tmp.path(), now));
    assert_eq!(lines.len(), 2, "append-only: both events must remain");
}

#[test]
fn t2_utc_date_rotation_uses_separate_files() {
    let tmp = tempfile::tempdir().unwrap();
    let before = at(2026, 12, 7, 23, 59, 59);
    let after = at(2026, 12, 8, 0, 0, 0);
    let mut diag: Vec<u8> = Vec::new();

    let f1 = day_file(tmp.path(), before);
    let f2 = day_file(tmp.path(), after);
    assert_eq!(
        f1.file_name().unwrap().to_str().unwrap(),
        "2026-12-07.jsonl"
    );
    assert_eq!(
        f2.file_name().unwrap().to_str().unwrap(),
        "2026-12-08.jsonl"
    );
    assert_eq!(
        f1.parent().unwrap(),
        tmp.path(),
        "day file lives directly in dir"
    );

    record_in(tmp.path(), &event(None), before, &mut diag).expect("before midnight");
    record_in(tmp.path(), &event(None), after, &mut diag).expect("after midnight");
    assert_eq!(
        read_lines(&f1).len(),
        1,
        "23:59:59 event belongs to 12-07 file"
    );
    assert_eq!(
        read_lines(&f2).len(),
        1,
        "00:00:00 event belongs to 12-08 file"
    );
}

#[test]
fn t3_unwritable_day_file_returns_write_err_and_counts_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let now = at(2026, 12, 7, 10, 0, 0);
    // A directory sitting at the day-file path makes the append fail even as root.
    std::fs::create_dir(day_file(tmp.path(), now)).unwrap();
    let mut diag: Vec<u8> = Vec::new();

    assert_eq!(
        write_failures_in(tmp.path()).expect("counter absent must be Ok(0)"),
        0,
        "precondition: no failures yet"
    );
    let r = record_in(tmp.path(), &event(None), now, &mut diag);
    assert!(
        matches!(r, Err(UsageError::Write { .. })),
        "expected Err(UsageError::Write), got {r:?}"
    );
    assert_eq!(
        write_failures_in(tmp.path()).expect("counter readable"),
        1,
        "a failed append must add exactly one write-failures line"
    );
    let counter = read_lines(&tmp.path().join(WRITE_FAILURES_FILE));
    assert_eq!(counter.len(), 1, "write-failures must hold one line");
}

#[test]
fn t4_unwritable_dir_returns_counter_also_failed_and_writes_diag() {
    let tmp = tempfile::tempdir().unwrap();
    // A regular file where the directory should be: nothing can be created below it.
    let blocker = tmp.path().join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    let dir = blocker.join("usage");
    let now = at(2026, 12, 7, 10, 0, 0);
    let mut diag: Vec<u8> = Vec::new();

    let r = record_in(&dir, &event(None), now, &mut diag);
    assert!(
        matches!(r, Err(UsageError::CounterAlsoFailed { .. })),
        "expected Err(UsageError::CounterAlsoFailed), got {r:?}"
    );
    let text = String::from_utf8_lossy(&diag);
    assert!(
        !text.trim().is_empty(),
        "diag sink must receive at least one diagnostic line when the counter also fails"
    );
}

#[test]
fn t5_concurrent_appends_do_not_corrupt_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = Arc::new(tmp.path().to_path_buf());
    let now = at(2026, 12, 7, 12, 0, 0);
    let mut handles = Vec::new();
    for t in 0..8 {
        let dir = Arc::clone(&dir);
        handles.push(std::thread::spawn(move || {
            let mut diag: Vec<u8> = Vec::new();
            for i in 0..200 {
                let ev = Event {
                    kind: Kind::Cli,
                    name: Token::new(&format!("thread-{t}")).unwrap(),
                    sub: Some(Token::new(&format!("n{i}")).unwrap()),
                    outcome: Outcome::NotApplicable,
                    session: Some(format!("s{t}")),
                    rule: None,
                };
                record_in(&dir, &ev, now, &mut diag).expect("append must succeed");
            }
        }));
    }
    for h in handles {
        h.join().expect("writer thread panicked");
    }
    let lines = read_lines(&day_file(tmp.path(), now));
    assert_eq!(
        lines.len(),
        1600,
        "8 threads x 200 events must yield 1600 lines"
    );
    for (i, l) in lines.iter().enumerate() {
        let v: Result<serde_json::Value, _> = serde_json::from_str(l);
        assert!(
            v.is_ok(),
            "line {i} is not valid JSON (interleaved write?): {l:?}"
        );
    }
}

#[test]
fn t6_schema_has_no_body_fields_and_session_is_hashed() {
    let now = at(2026, 12, 7, 12, 0, 0);
    let raw = "RAW-SESSION-ID-0123456789";
    let line = to_line(&event(Some(raw)), now);

    let v: serde_json::Value = serde_json::from_str(&line)
        .unwrap_or_else(|e| panic!("to_line output is not JSON: {e}: {line:?}"));
    let obj = v.as_object().expect("object");
    for forbidden in ["command", "prompt", "tool_input"] {
        assert!(
            !obj.contains_key(forbidden),
            "key {forbidden:?} must not exist"
        );
    }
    assert!(
        !line.contains('\n'),
        "to_line must be a single line without newline"
    );
    assert!(
        !line.contains(raw),
        "raw session id must not appear in the line: {line}"
    );

    let h1 = session_hash(raw);
    assert!(!h1.is_empty(), "session_hash must not be empty");
    assert!(!h1.contains(raw), "hash must not embed the raw id");
    assert_eq!(h1, session_hash(raw), "session_hash must be deterministic");
    assert_ne!(
        h1,
        session_hash("another-id"),
        "different ids must hash differently"
    );
    assert_eq!(
        obj["session"],
        serde_json::json!(h1),
        "line carries the hash"
    );

    let none_line = to_line(&event(None), now);
    let nv: serde_json::Value = serde_json::from_str(&none_line)
        .unwrap_or_else(|e| panic!("to_line(None) is not JSON: {e}: {none_line:?}"));
    assert!(
        nv["session"].is_null(),
        "session None must serialize as JSON null"
    );
    assert!(
        nv.as_object().unwrap().contains_key("session"),
        "session key must still be present (null), not omitted"
    );
}

#[test]
fn t7_write_failures_absent_counter_is_ok_zero() {
    let tmp = tempfile::tempdir().unwrap();
    let r = write_failures_in(tmp.path());
    assert!(
        matches!(r, Ok(0)),
        "missing counter file must be Ok(0), got {r:?}"
    );
}

#[test]
fn t8_kind_and_outcome_serialize_as_specified() {
    let now = at(2026, 12, 7, 12, 0, 0);
    let kinds = [
        (Kind::Gate, "gate"),
        (Kind::Pretooluse, "pretooluse"),
        (Kind::Hook, "hook"),
        (Kind::Cli, "cli"),
        (Kind::Skill, "skill"),
        (Kind::Heartbeat, "heartbeat"),
    ];
    for (k, s) in kinds {
        let ev = Event {
            kind: k,
            ..event(None)
        };
        let v: serde_json::Value = serde_json::from_str(&to_line(&ev, now))
            .unwrap_or_else(|e| panic!("to_line not JSON for kind {s}: {e}"));
        assert_eq!(v["kind"], s, "Kind::{k:?} must serialize as {s:?}");
    }
    let outcomes = [
        (Outcome::Allow, "allow"),
        (Outcome::Block, "block"),
        (Outcome::Panic, "panic"),
        (Outcome::NotApplicable, "n/a"),
    ];
    for (o, s) in outcomes {
        let ev = Event {
            outcome: o,
            ..event(None)
        };
        let v: serde_json::Value = serde_json::from_str(&to_line(&ev, now))
            .unwrap_or_else(|e| panic!("to_line not JSON for outcome {s}: {e}"));
        assert_eq!(v["outcome"], s, "Outcome::{o:?} must serialize as {s:?}");
    }
}
