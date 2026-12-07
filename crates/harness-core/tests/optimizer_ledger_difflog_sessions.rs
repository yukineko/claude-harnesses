#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests for `harness_core::optimizer::ledger::read_difflog_sessions`
//! (S3-O1 slice 4). Written from the contract, not from the implementation.

use std::path::Path;

use chrono::{TimeZone, Utc};
use harness_core::optimizer::ledger::{
    find, read_difflog_sessions, SourceData, SourceId, SourceReport,
};
use harness_core::usage_log::session_hash;
use harness_core::verdict::Determination;

const SHA: &str = "938a6e24c318450b8bc7f9624ad2641900e1af44";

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

fn put(dir: &Path, name: &str, body: &str) {
    std::fs::write(dir.join(name), body).unwrap();
}

fn rec(id: &str, project: &str, ts: &str) -> String {
    format!(
        "{{\"session_id\":\"{id}\",\"start_sha\":\"{SHA}\",\"project\":\"{project}\",\"started_at\":\"{ts}\"}}"
    )
}

#[test]
fn missing_dir_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("missing");
    let r = read_difflog_sessions(&missing);
    assert_eq!(r.source, SourceId::DifflogSessions);
    assert_eq!(r.path, missing);
    assert_eq!(r.bad_lines, 0);
    let _ = undet_reason(&r);
}

#[test]
fn non_json_names_and_subdirs_are_ignored_and_empty_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "notes.txt", "garbage");
    put(d.path(), "x.json.bak", "garbage");
    std::fs::create_dir(d.path().join("sub.json")).unwrap();
    let r = read_difflog_sessions(d.path());
    assert_eq!(r.bad_lines, 0);
    assert!(known(&r).observations.is_empty());
}

#[test]
fn good_files_become_observations_in_filename_order() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "b.json",
        &rec("sid-b", "proj-b", "2026-12-07T14:56:17+09:00"),
    );
    put(
        d.path(),
        "a.json",
        &rec("sid-a", "proj-a", "2026-12-07T05:56:17Z"),
    );
    let r = read_difflog_sessions(d.path());
    assert_eq!(r.source, SourceId::DifflogSessions);
    assert_eq!(r.bad_lines, 0);
    let obs = &known(&r).observations;
    assert_eq!(obs.len(), 2);
    let a = &obs[0];
    assert_eq!(a.source, SourceId::DifflogSessions);
    assert_eq!(a.kind, "difflog-session");
    assert_eq!(a.subject, "proj-a");
    assert_eq!(a.event, "started");
    assert_eq!(a.sub, None);
    assert_eq!(a.original_event, None);
    assert_eq!(a.ts, Utc.with_ymd_and_hms(2026, 12, 7, 5, 56, 17).unwrap());
    assert_eq!(a.session, Some(session_hash("sid-a")));
    let b = &obs[1];
    assert_eq!(b.subject, "proj-b");
    assert_eq!(b.ts, Utc.with_ymd_and_hms(2026, 12, 7, 5, 56, 17).unwrap());
    assert_eq!(b.session, Some(session_hash("sid-b")));
}

#[test]
fn empty_project_and_empty_start_sha_are_allowed() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "a.json",
        "{\"session_id\":\"s\",\"start_sha\":\"\",\"project\":\"\",\"started_at\":\"2026-12-07T05:56:17Z\"}",
    );
    let r = read_difflog_sessions(d.path());
    assert_eq!(r.bad_lines, 0);
    let obs = &known(&r).observations;
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].subject, "");
}

#[test]
fn each_malformed_shape_counts_bad_and_poisons_result() {
    let ok = "2026-12-07T05:56:17Z";
    let cases: Vec<(&str, String)> = vec![
        ("notjson", "not json {".to_string()),
        ("array", "[1,2]".to_string()),
        (
            "sid_missing",
            format!("{{\"start_sha\":\"{SHA}\",\"project\":\"p\",\"started_at\":\"{ok}\"}}"),
        ),
        (
            "sid_num",
            format!("{{\"session_id\":5,\"start_sha\":\"{SHA}\",\"project\":\"p\",\"started_at\":\"{ok}\"}}"),
        ),
        (
            "sid_empty",
            format!("{{\"session_id\":\"\",\"start_sha\":\"{SHA}\",\"project\":\"p\",\"started_at\":\"{ok}\"}}"),
        ),
        (
            "ts_missing",
            format!("{{\"session_id\":\"s\",\"start_sha\":\"{SHA}\",\"project\":\"p\"}}"),
        ),
        (
            "ts_num",
            format!("{{\"session_id\":\"s\",\"start_sha\":\"{SHA}\",\"project\":\"p\",\"started_at\":1}}"),
        ),
        (
            "ts_bad",
            format!("{{\"session_id\":\"s\",\"start_sha\":\"{SHA}\",\"project\":\"p\",\"started_at\":\"yesterday\"}}"),
        ),
        (
            "proj_missing",
            format!("{{\"session_id\":\"s\",\"start_sha\":\"{SHA}\",\"started_at\":\"{ok}\"}}"),
        ),
        (
            "proj_num",
            format!("{{\"session_id\":\"s\",\"start_sha\":\"{SHA}\",\"project\":3,\"started_at\":\"{ok}\"}}"),
        ),
        (
            "sha_missing",
            format!("{{\"session_id\":\"s\",\"project\":\"p\",\"started_at\":\"{ok}\"}}"),
        ),
        (
            "sha_num",
            format!("{{\"session_id\":\"s\",\"start_sha\":7,\"project\":\"p\",\"started_at\":\"{ok}\"}}"),
        ),
    ];
    for (name, body) in cases {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "good.json", &rec("g", "gp", ok));
        put(d.path(), "bad.json", &body);
        let r = read_difflog_sessions(d.path());
        assert_eq!(r.bad_lines, 1, "case {name}");
        let reason = undet_reason(&r);
        assert!(reason.contains('1'), "case {name}: {reason}");
        assert!(
            reason.contains(&d.path().display().to_string()),
            "case {name}: {reason}"
        );
    }
}

#[test]
fn bad_count_is_decimal_in_reason() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..12 {
        put(d.path(), &format!("bad{i:02}.json"), "nope");
    }
    let r = read_difflog_sessions(d.path());
    assert_eq!(r.bad_lines, 12);
    assert!(undet_reason(&r).contains("12"));
}

#[test]
fn sha_and_raw_session_id_do_not_leak() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "a.json",
        &rec("RAW-SESSION-ID-XYZ", "p", "2026-12-07T05:56:17Z"),
    );
    let r = read_difflog_sessions(d.path());
    let dump = format!("{:?}", known(&r).observations);
    assert!(!dump.contains(SHA));
    assert!(!dump.contains("RAW-SESSION-ID-XYZ"));
}

#[test]
fn reading_twice_is_deterministic() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a.json", &rec("s1", "p1", "2026-12-07T05:56:17Z"));
    put(d.path(), "b.json", &rec("s2", "p2", "2026-12-07T06:00:00Z"));
    let x = read_difflog_sessions(d.path());
    let y = read_difflog_sessions(d.path());
    assert_eq!(
        format!("{:?}", known(&x).observations),
        format!("{:?}", known(&y).observations)
    );
}

#[test]
fn find_with_unreadable_difflog_and_no_match_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let bad = read_difflog_sessions(&d.path().join("missing"));
    let k = tempfile::tempdir().unwrap();
    put(k.path(), "a.json", &rec("s", "p", "2026-12-07T05:56:17Z"));
    let good = read_difflog_sessions(k.path());
    let reports = [bad, good];
    let out = find(&reports, |_| false);
    assert!(matches!(out, Determination::Undetermined(_)));
}

#[test]
fn find_all_known_no_match_is_known_empty_and_match_is_known() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "a.json",
        &rec("s", "proj", "2026-12-07T05:56:17Z"),
    );
    let reports = [read_difflog_sessions(d.path())];
    match find(&reports, |o| o.subject == "other") {
        Determination::Known(v) => assert!(v.is_empty()),
        Determination::Undetermined(u) => panic!("{}", u.as_str()),
    }
    match find(&reports, |o| o.subject == "proj") {
        Determination::Known(v) => assert_eq!(v.len(), 1),
        Determination::Undetermined(u) => panic!("{}", u.as_str()),
    }
}
