#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests for `harness_core::optimizer::ledger` review fixes
//! (S3-O1): `find(&[])`, schema/`ts`/`session` validation, `sub`,
//! `original_event`, and a blocklog round trip.
//! Written from the module doc and pub API doc comments only.

use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone, Utc};
use harness_core::blocklog::{self, Block, DecisionKind};
use harness_core::optimizer::ledger::{
    find, read_blastguard_blocks, read_usage_log, Observation, SourceData, SourceId, SourceReport,
};
use harness_core::usage_log::{self, Event, Kind, Outcome, Token};
use harness_core::verdict::Determination;

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 7, 10, 0, 0).unwrap()
}

fn rec(dir: &Path, ev: &Event) {
    let mut diag: Vec<u8> = Vec::new();
    usage_log::record_in(dir, ev, t0(), &mut diag).expect("record_in must succeed");
}

fn ev(sub: Option<&str>, session: Option<&str>) -> Event {
    Event {
        kind: Kind::Hook,
        name: Token::new("ctxrot").unwrap(),
        sub: sub.map(|s| Token::new(s).unwrap()),
        outcome: Outcome::Allow,
        session: session.map(|s| s.to_string()),
        rule: None,
    }
}

/// The single `*.jsonl` day file in `dir`.
fn day_file(dir: &Path) -> PathBuf {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    assert_eq!(v.len(), 1, "expected exactly one day file");
    v.pop().unwrap()
}

/// Write one usage event, then rewrite its line with `mutate` applied.
fn usage_dir_with(e: &Event, mutate: impl Fn(&mut serde_json::Value)) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    rec(d.path(), e);
    let f = day_file(d.path());
    let text = std::fs::read_to_string(&f).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    mutate(&mut v);
    std::fs::write(&f, format!("{v}\n")).unwrap();
    d
}

fn undet_reason(r: &SourceReport) -> String {
    match &r.result {
        Determination::Known(d) => panic!("expected Undetermined, got Known({d:?})"),
        Determination::Undetermined(u) => u.as_str().to_string(),
    }
}

fn known(r: &SourceReport) -> &SourceData {
    match &r.result {
        Determination::Known(d) => d,
        Determination::Undetermined(u) => {
            panic!("expected Known, got Undetermined: {}", u.as_str())
        }
    }
}

fn block_value(
    decision: &str,
    original: &str,
    session: Option<&str>,
    ts: i64,
    v: i64,
) -> serde_json::Value {
    serde_json::json!({
        "actor": "main", "agent_id": null, "blastguard_version": "0.2.1",
        "command": "c", "cwd": "/x", "decision": decision, "decision_kind": "static",
        "file_path": null, "original_decision": original, "reason": "r",
        "rule_id": "R1", "session_id": session, "system_harm": false,
        "tool_input": {"command": "c"}, "tool_input_bytes": 1,
        "tool_input_capped": false, "tool_input_sha256": "00",
        "tool_name": "Bash", "ts": ts, "v": v
    })
}

fn blocks_file(v: &serde_json::Value) -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("blocks.jsonl");
    std::fs::write(&p, format!("{v}\n")).unwrap();
    (d, p)
}

#[test]
fn find_on_empty_reports_is_undetermined() {
    let r = find(&[], |_: &Observation| true);
    assert!(
        matches!(r, Determination::Undetermined(_)),
        "no source consulted must be Undetermined, not Known(empty)"
    );
}

#[test]
fn usage_line_with_wrong_version_is_bad() {
    let d = usage_dir_with(&ev(None, None), |v| v["v"] = serde_json::json!(2));
    let r = read_usage_log(d.path());
    assert_eq!(r.bad_lines, 1, "unknown v=2 line must be counted bad");
    undet_reason(&r);
}

#[test]
fn blocks_line_with_wrong_version_is_bad() {
    let (_d, p) = blocks_file(&block_value("deny", "deny", None, 1_700_000_000, 3));
    let r = read_blastguard_blocks(&p);
    assert_eq!(r.bad_lines, 1, "unknown v=3 line must be counted bad");
    undet_reason(&r);
}

#[test]
fn blocks_nonpositive_ts_is_bad() {
    for ts in [0i64, -5] {
        let (_d, p) = blocks_file(&block_value("deny", "deny", None, ts, 1));
        let r = read_blastguard_blocks(&p);
        assert_eq!(r.bad_lines, 1, "ts={ts} (<= 0) must be bad");
        undet_reason(&r);
    }
}

#[test]
fn usage_session_not_64_hex_is_bad() {
    let d = usage_dir_with(&ev(None, None), |v| {
        v["session"] = serde_json::json!("raw-session-id")
    });
    let r = read_usage_log(d.path());
    assert_eq!(r.bad_lines, 1, "non-hash session must be bad");
    undet_reason(&r);
}

#[test]
fn usage_session_null_is_ok_and_none() {
    let d = usage_dir_with(&ev(None, Some("raw")), |v| {
        v["session"] = serde_json::Value::Null
    });
    let r = read_usage_log(d.path());
    assert_eq!(r.bad_lines, 0, "null session is a valid record");
    let o = &known(&r).observations;
    assert_eq!(o.len(), 1, "one observation");
    assert_eq!(o[0].session, None, "null session maps to None");
}

#[test]
fn usage_dir_without_jsonl_is_undetermined() {
    let empty = tempfile::tempdir().unwrap();
    undet_reason(&read_usage_log(empty.path()));
    let txt = tempfile::tempdir().unwrap();
    std::fs::write(txt.path().join("notes.txt"), "hello").unwrap();
    undet_reason(&read_usage_log(txt.path()));
}

#[test]
fn usage_sub_is_copied_and_null_is_none() {
    let d = tempfile::tempdir().unwrap();
    rec(d.path(), &ev(Some("guard"), None));
    let r = read_usage_log(d.path());
    assert_eq!(
        known(&r).observations[0].sub.as_deref(),
        Some("guard"),
        "sub copied"
    );
    assert_eq!(
        known(&r).observations[0].original_event,
        None,
        "usage has no original_event"
    );

    let d2 = tempfile::tempdir().unwrap();
    rec(d2.path(), &ev(None, None));
    let r2 = read_usage_log(d2.path());
    assert_eq!(known(&r2).observations[0].sub, None, "null sub is None");
}

#[test]
fn blocks_original_decision_goes_to_original_event() {
    let (_d, p) = blocks_file(&block_value("deny", "ask", None, 1_700_000_000, 1));
    let r = read_blastguard_blocks(&p);
    assert_eq!(r.bad_lines, 0, "valid line");
    let o = &known(&r).observations[0];
    assert_eq!(o.event, "deny", "event is the printed decision");
    assert_eq!(
        o.original_event.as_deref(),
        Some("ask"),
        "original_decision copied"
    );
    assert_eq!(o.kind, "block", "every block line has kind=block");
}

#[test]
fn blocklog_writer_round_trip_is_known_one() {
    let d = tempfile::tempdir().unwrap();
    let block = Block {
        decision: "deny",
        kind: DecisionKind::Deny,
        actor: "interactive",
        system_harm: false,
        reason: "because",
        rule_id: "RULE_X",
        blastguard_version: "0.0.0-test",
        shape: None,
    };
    let path = blocklog::write(d.path(), "{}", true, &block).expect("write must succeed");
    let r = read_blastguard_blocks(&path);
    assert_eq!(r.source, SourceId::BlastguardBlocks, "source id");
    assert_eq!(r.bad_lines, 0, "a line from the real writer must parse");
    let o = &known(&r).observations;
    assert_eq!(o.len(), 1, "one written line, one observation");
    assert_eq!(o[0].event, "deny", "decision round-trips");
    assert_eq!(
        o[0].original_event.as_deref(),
        Some("deny"),
        "Deny's original is deny"
    );
}
