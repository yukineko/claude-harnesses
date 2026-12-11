#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests for `harness_core::optimizer::ledger` (S3-O1).
//! Written from the module doc and pub API doc comments only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone, Utc};
use harness_core::optimizer::ledger::{
    find, read_blastguard_blocks, read_usage_log, Observation, SourceData, SourceId, SourceReport,
};
use harness_core::usage_log::{self, Event, Kind, Outcome, Token};
use harness_core::verdict::Determination;

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 7, 10, 0, 0).unwrap()
}

fn t1() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 7, 10, 5, 30).unwrap()
}

fn rec(dir: &Path, ev: &Event, now: DateTime<Utc>) {
    let mut diag: Vec<u8> = Vec::new();
    usage_log::record_in(dir, ev, now, &mut diag).expect("record_in must succeed");
}

fn ev_gate() -> Event {
    Event {
        kind: Kind::Gate,
        name: Token::new("donegate").unwrap(),
        sub: None,
        outcome: Outcome::Block,
        session: Some("raw-session-A".to_string()),
        rule: None,
    }
}

fn ev_hook() -> Event {
    Event {
        kind: Kind::Hook,
        name: Token::new("ctxrot").unwrap(),
        sub: Some(Token::new("guard").unwrap()),
        outcome: Outcome::Allow,
        session: Some("raw-session-B".to_string()),
        rule: None,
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

fn undet_reason(r: &SourceReport) -> String {
    match &r.result {
        Determination::Known(d) => panic!("expected Undetermined, got Known({d:?})"),
        Determination::Undetermined(u) => u.as_str().to_string(),
    }
}

fn is_known(r: &SourceReport) -> bool {
    matches!(r.result, Determination::Known(_))
}

const CMD: &str = "CMD_MARKER_rm_-rf_zzz";
const TOOL_INPUT: &str = "TOOLINPUT_MARKER_qqq";
const REASON: &str = "REASON_MARKER_because_www";
const CWD: &str = "/CWD_MARKER/xxx";

fn block_line(rule_id: Option<&str>, decision: &str, session: &str, ts: i64) -> String {
    serde_json::json!({
        "actor": "main",
        "agent_id": null,
        "blastguard_version": "0.2.1",
        "command": CMD,
        "cwd": CWD,
        "decision": decision,
        "decision_kind": "static",
        "file_path": null,
        "original_decision": decision,
        "reason": REASON,
        "rule_id": rule_id,
        "session_id": session,
        "system_harm": false,
        "tool_input": {"command": TOOL_INPUT},
        "tool_input_bytes": 20,
        "tool_input_capped": false,
        "tool_input_sha256": "00",
        "tool_name": "Bash",
        "ts": ts,
        // The real writer's schema version (blocklog::VERSION); a literal 1
        // here was a fixture error once the reader started checking `v`.
        "v": harness_core::blocklog::VERSION
    })
    .to_string()
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(p: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        if p.is_dir() {
            out.insert(p.to_path_buf(), None);
            let mut es: Vec<_> = std::fs::read_dir(p)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            es.sort();
            for e in es {
                walk(&e, out);
            }
        } else {
            out.insert(p.to_path_buf(), Some(std::fs::read(p).unwrap()));
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

// ---------- (1) ----------
#[test]
fn usage_log_two_events_are_read_as_known_and_match_source_events() {
    let d = tempfile::tempdir().unwrap();
    rec(d.path(), &ev_gate(), t0());
    rec(d.path(), &ev_hook(), t1());
    let r = read_usage_log(d.path());
    assert_eq!(r.source, SourceId::UsageLog, "source must be UsageLog");
    assert_eq!(r.bad_lines, 0, "clean day file has no bad lines");
    let obs = &known(&r).observations;
    assert_eq!(
        obs.len(),
        2,
        "two recorded events must yield two observations"
    );
    let mut sorted: Vec<&Observation> = obs.iter().collect();
    sorted.sort_by_key(|o| o.ts);
    let (a, b) = (sorted[0], sorted[1]);
    assert_eq!(a.source, SourceId::UsageLog);
    assert_eq!(a.ts, t0(), "ts must equal the recorded timestamp");
    assert_eq!(a.kind, "gate", "kind = entry kind");
    assert_eq!(a.subject, "donegate", "subject = name");
    assert_eq!(a.event, "block", "event = outcome");
    assert_eq!(
        a.session,
        Some(usage_log::session_hash("raw-session-A")),
        "session = session_hash"
    );
    assert_eq!(b.ts, t1());
    assert_eq!(b.kind, "hook");
    assert_eq!(b.subject, "ctxrot");
    assert_eq!(b.event, "allow");
    assert_eq!(b.session, Some(usage_log::session_hash("raw-session-B")));
}

// ---------- (2) ----------
#[test]
fn usage_log_empty_day_file_is_known_empty_and_missing_dir_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("2026-12-07.jsonl"), b"").unwrap();
    let empty = read_usage_log(d.path());
    assert!(
        known(&empty).observations.is_empty(),
        "read OK with zero records is Known(empty)"
    );

    let missing = d.path().join("no-such-dir");
    let m = read_usage_log(&missing);
    let reason = undet_reason(&m);
    assert!(!reason.is_empty(), "Undetermined must carry a reason");
    assert!(
        is_known(&empty) && !is_known(&m),
        "empty and missing must be different determinations"
    );
}

// ---------- (3) ----------
#[test]
fn usage_log_bad_line_is_undetermined_with_count_blank_lines_not_bad() {
    let d = tempfile::tempdir().unwrap();
    rec(d.path(), &ev_gate(), t0());
    let p = usage_log::day_file(d.path(), t0());
    let mut s = std::fs::read_to_string(&p).unwrap();
    s.push_str("this is not json\n\n   \n");
    std::fs::write(&p, s).unwrap();
    let r = read_usage_log(d.path());
    let reason = undet_reason(&r);
    assert_eq!(
        r.bad_lines, 1,
        "exactly the one non-JSON line counts; blank lines do not"
    );
    assert!(
        reason.contains('1'),
        "reason must mention the count 1: {reason}"
    );
}

#[test]
fn usage_log_only_blank_lines_is_not_bad() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("2026-12-07.jsonl"), b"\n\n  \n").unwrap();
    let r = read_usage_log(d.path());
    assert_eq!(r.bad_lines, 0, "blank lines are never bad");
    assert!(
        known(&r).observations.is_empty(),
        "blank-only file reads as Known(empty)"
    );
}

// ---------- (4) ----------
#[test]
fn usage_log_write_failures_makes_it_undetermined() {
    let d = tempfile::tempdir().unwrap();
    rec(d.path(), &ev_gate(), t0());
    std::fs::write(
        d.path().join(usage_log::WRITE_FAILURES_FILE),
        "{\"ts\":\"2026-12-07T10:00:00.000Z\",\"file\":\"x\"}\n",
    )
    .unwrap();
    let r = read_usage_log(d.path());
    let reason = undet_reason(&r);
    assert!(!reason.is_empty(), "must carry a reason");
}

// ---------- (5) ----------
#[test]
fn blocks_two_lines_are_normalized_without_sensitive_fields() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("blocks.jsonl");
    let body = format!(
        "{}\n{}\n",
        block_line(Some("rm-rf-root"), "deny", "sess-1", 1_796_637_600),
        block_line(None, "ask", "sess-2", 1_796_637_700)
    );
    std::fs::write(&p, body).unwrap();
    let r = read_blastguard_blocks(&p);
    assert_eq!(r.source, SourceId::BlastguardBlocks);
    assert_eq!(r.bad_lines, 0);
    let obs = &known(&r).observations;
    assert_eq!(obs.len(), 2, "two lines -> two observations");
    let mut v: Vec<&Observation> = obs.iter().collect();
    v.sort_by_key(|o| o.ts);
    assert_eq!(v[0].source, SourceId::BlastguardBlocks);
    assert_eq!(v[0].kind, "block");
    assert_eq!(v[0].subject, "rm-rf-root");
    assert_eq!(v[0].event, "deny");
    assert_eq!(
        v[0].ts,
        Utc.timestamp_opt(1_796_637_600, 0).unwrap(),
        "ts is unix seconds"
    );
    assert_eq!(v[0].session, Some(usage_log::session_hash("sess-1")));
    assert_eq!(v[1].subject, "<absent>", "null rule_id -> <absent>");
    assert_eq!(v[1].event, "ask");
    assert_eq!(v[1].session, Some(usage_log::session_hash("sess-2")));
    for o in obs {
        let dump = format!("{o:?}");
        for m in [CMD, TOOL_INPUT, REASON, CWD, "CWD_MARKER"] {
            assert!(!dump.contains(m), "observation leaked {m}: {dump}");
        }
    }
}

// ---------- (6) ----------
#[test]
fn blocks_missing_file_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let r = read_blastguard_blocks(&d.path().join("blocks.jsonl"));
    assert!(
        !undet_reason(&r).is_empty(),
        "missing blocks.jsonl is Undetermined, not empty"
    );
}

#[test]
fn blocks_bad_line_is_undetermined_with_bad_lines() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("blocks.jsonl");
    let body = format!(
        "{}\nnot json at all\n\n",
        block_line(Some("r"), "deny", "s", 1_796_637_600)
    );
    std::fs::write(&p, body).unwrap();
    let r = read_blastguard_blocks(&p);
    assert_eq!(r.bad_lines, 1, "one unparseable non-empty line");
    let reason = undet_reason(&r);
    assert!(
        reason.contains('1'),
        "reason must mention the count: {reason}"
    );
}

// ---------- (7) ----------
fn report_known(obs: Vec<Observation>) -> SourceReport {
    SourceReport {
        source: SourceId::UsageLog,
        path: PathBuf::from("synthetic"),
        result: Determination::Known(SourceData { observations: obs }),
        bad_lines: 0,
    }
}

fn some_obs(subject: &str) -> Observation {
    Observation {
        source: SourceId::UsageLog,
        ts: t0(),
        kind: "gate".into(),
        subject: subject.into(),
        sub: None,
        event: "block".into(),
        original_event: None,
        session: None,
    }
}

/// A genuinely Undetermined report, produced by the public reader (missing dir).
fn report_undet(base: &Path) -> SourceReport {
    let r = read_usage_log(&base.join("absent-dir"));
    assert!(!is_known(&r), "precondition: missing dir is Undetermined");
    r
}

#[test]
fn find_all_known_no_match_is_known_empty() {
    let reports = [report_known(vec![some_obs("a")]), report_known(vec![])];
    match find(&reports, |o| o.subject == "zzz") {
        Determination::Known(v) => {
            assert!(v.is_empty(), "no match across all-known is Known(empty)")
        }
        Determination::Undetermined(u) => panic!("expected Known(empty): {}", u.as_str()),
    }
}

#[test]
fn find_one_undetermined_and_no_match_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let reports = [report_known(vec![some_obs("a")]), report_undet(d.path())];
    assert!(
        matches!(
            find(&reports, |o| o.subject == "zzz"),
            Determination::Undetermined(_)
        ),
        "'none' needs every source known"
    );
}

#[test]
fn find_match_in_known_stands_even_if_other_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let reports = [
        report_undet(d.path()),
        report_known(vec![some_obs("a"), some_obs("b")]),
    ];
    match find(&reports, |o| o.subject == "b") {
        Determination::Known(v) => {
            assert_eq!(v.len(), 1, "exactly the matching observation");
            assert_eq!(v[0].subject, "b");
        }
        Determination::Undetermined(u) => panic!("positive finding must stand: {}", u.as_str()),
    }
}

// ---------- (8) ----------
#[test]
fn readers_do_not_modify_or_create_anything() {
    let d = tempfile::tempdir().unwrap();
    rec(d.path(), &ev_gate(), t0());
    std::fs::write(
        d.path().join("blocks.jsonl"),
        format!(
            "{}\nbad\n",
            block_line(Some("r"), "deny", "s", 1_796_637_600)
        ),
    )
    .unwrap();
    let before = snapshot(d.path());
    let _ = read_usage_log(d.path());
    let _ = read_blastguard_blocks(&d.path().join("blocks.jsonl"));
    assert_eq!(
        snapshot(d.path()),
        before,
        "reading must not change bytes or file list"
    );

    let missing = d.path().join("never-created");
    let _ = read_usage_log(&missing);
    let _ = read_blastguard_blocks(&missing.join("blocks.jsonl"));
    assert!(
        !missing.exists(),
        "reading a missing path must not create it"
    );
    assert_eq!(
        snapshot(d.path()),
        before,
        "still unchanged after reading missing paths"
    );
}
