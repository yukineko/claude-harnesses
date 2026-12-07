#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests for `harness_core::optimizer::ledger::read_tdd_proofs`
//! (S3-O1 slice 3). Written from the contract, not from the implementation.

use std::path::Path;

use chrono::{TimeZone, Utc};
use harness_core::optimizer::ledger::{
    find, read_tdd_proofs, read_usage_log, SourceData, SourceId, SourceReport,
};
use harness_core::usage_log::session_hash;
use harness_core::verdict::Determination;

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

fn red(task: &str, author: Option<&str>) -> String {
    let a = author
        .map(|a| format!("\"author\":\"{a}\","))
        .unwrap_or_default();
    format!(
        "{{{a}\"cmd\":\"SECRETCMD run\",\"exit_code\":101,\"output_tail\":\"SECRETTAIL\",\"passed\":false,\"phase\":\"red\",\"task\":\"{task}\",\"ts\":\"2026-07-24T13:49:00.123+09:00\"}}"
    )
}

fn green(task: &str) -> String {
    format!(
        "{{\"author\":\"auth-1\",\"cmd\":\"SECRETCMD run\",\"exit_code\":0,\"passed\":true,\"phase\":\"green\",\"red_proof\":\"/SECRETPATH/x.red.json\",\"task\":\"{task}\",\"ts\":\"2026-07-24T13:50:00+09:00\"}}"
    )
}

// ---- 1 ----
#[test]
fn missing_dir_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("nope");
    let r = read_tdd_proofs(&p);
    assert_eq!(r.source, SourceId::TddProofs);
    assert_eq!(r.path, p);
    assert_eq!(r.bad_lines, 0);
    undet_reason(&r);
}

#[test]
fn path_that_is_a_file_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("f");
    std::fs::write(&p, "x").unwrap();
    let r = read_tdd_proofs(&p);
    assert_eq!(r.bad_lines, 0);
    undet_reason(&r);
}

// ---- 2 ----
#[test]
fn empty_dir_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    let r = read_tdd_proofs(d.path());
    assert_eq!(r.source, SourceId::TddProofs);
    assert_eq!(r.path, d.path());
    assert!(known(&r).observations.is_empty());
}

#[test]
fn non_proof_names_and_subdirs_are_ignored() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "notes.txt", "garbage");
    put(d.path(), "foo.json", "garbage");
    put(d.path(), "x.red.json.bak", "garbage");
    std::fs::create_dir(d.path().join("sub.red.json")).unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    let r = read_tdd_proofs(d.path());
    assert_eq!(r.bad_lines, 0);
    assert!(known(&r).observations.is_empty());
}

// ---- 3 ----
#[test]
fn good_files_map_to_observations_in_name_order() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "b-task.green.json", &green("b-task"));
    put(d.path(), "a-task.red.json", &red("a-task", Some("auth-0")));
    let r = read_tdd_proofs(d.path());
    assert_eq!(r.bad_lines, 0);
    let obs = &known(&r).observations;
    assert_eq!(obs.len(), 2);
    let a = &obs[0];
    assert_eq!(a.source, SourceId::TddProofs);
    assert_eq!(a.kind, "tdd-proof");
    assert_eq!(a.subject, "a-task");
    assert_eq!(a.event, "red");
    assert_eq!(a.sub.as_deref(), Some("fail"));
    assert_eq!(
        a.ts,
        Utc.with_ymd_and_hms(2026, 7, 24, 4, 49, 0).unwrap() + chrono::Duration::milliseconds(123)
    );
    assert_eq!(a.session, Some(session_hash("auth-0")));
    assert_eq!(a.original_event, None);
    let b = &obs[1];
    assert_eq!(b.subject, "b-task");
    assert_eq!(b.event, "green");
    assert_eq!(b.sub.as_deref(), Some("pass"));
    assert_eq!(b.ts, Utc.with_ymd_and_hms(2026, 7, 24, 4, 50, 0).unwrap());
    assert_eq!(b.session, Some(session_hash("auth-1")));
}

#[test]
fn missing_author_gives_no_session_and_hex_suffix_names_are_read() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "t.0123456789abcdef.red.json", &red("t", None));
    let r = read_tdd_proofs(d.path());
    assert_eq!(r.bad_lines, 0);
    let obs = &known(&r).observations;
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].session, None);
}

#[test]
fn byte_order_not_locale_order() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "b.red.json", &red("tb", None));
    put(d.path(), "B.red.json", &red("tB", None));
    put(d.path(), "a.red.json", &red("ta", None));
    let r = read_tdd_proofs(d.path());
    let subjects: Vec<_> = known(&r)
        .observations
        .iter()
        .map(|o| o.subject.clone())
        .collect();
    assert_eq!(subjects, vec!["tB", "ta", "tb"]);
}

// ---- 4 ----
fn assert_one_bad(name: &str, body: &str) {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "good.red.json", &red("good", None));
    put(d.path(), name, body);
    let r = read_tdd_proofs(d.path());
    assert_eq!(r.bad_lines, 1, "{name}: {body}");
    let why = undet_reason(&r);
    assert!(why.contains('1'), "{why}");
    assert!(why.contains(d.path().to_str().unwrap()), "{why}");
}

const TS: &str = "\"ts\":\"2026-07-24T13:49:00+09:00\"";

#[test]
fn bad_not_json() {
    assert_one_bad("x.red.json", "{not json");
}
#[test]
fn bad_not_object() {
    assert_one_bad("x.red.json", "[1,2]");
}
#[test]
fn bad_task_missing() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"phase\":\"red\",\"passed\":false,{TS}}}"),
    );
}
#[test]
fn bad_task_not_string() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":5,\"phase\":\"red\",\"passed\":false,{TS}}}"),
    );
}
#[test]
fn bad_task_empty() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"\",\"phase\":\"red\",\"passed\":false,{TS}}}"),
    );
}
#[test]
fn bad_phase_missing() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"t\",\"passed\":false,{TS}}}"),
    );
}
#[test]
fn bad_phase_unknown() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"t\",\"phase\":\"blue\",\"passed\":false,{TS}}}"),
    );
}
#[test]
fn bad_phase_mismatches_filename() {
    assert_one_bad(
        "x.green.json",
        &format!("{{\"task\":\"t\",\"phase\":\"red\",\"passed\":false,{TS}}}"),
    );
}
#[test]
fn bad_passed_missing() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"t\",\"phase\":\"red\",{TS}}}"),
    );
}
#[test]
fn bad_passed_not_bool() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"t\",\"phase\":\"red\",\"passed\":\"no\",{TS}}}"),
    );
}
#[test]
fn bad_ts_missing() {
    assert_one_bad(
        "x.red.json",
        "{\"task\":\"t\",\"phase\":\"red\",\"passed\":false}",
    );
}
#[test]
fn bad_ts_unparseable() {
    assert_one_bad(
        "x.red.json",
        "{\"task\":\"t\",\"phase\":\"red\",\"passed\":false,\"ts\":\"yesterday\"}",
    );
}
#[test]
fn bad_author_not_string() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"t\",\"phase\":\"red\",\"passed\":false,\"author\":7,{TS}}}"),
    );
}
#[test]
fn bad_author_empty() {
    assert_one_bad(
        "x.red.json",
        &format!("{{\"task\":\"t\",\"phase\":\"red\",\"passed\":false,\"author\":\"\",{TS}}}"),
    );
}

#[test]
fn multiple_bad_files_counted_decimal() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "good.red.json", &red("good", None));
    for i in 0..12 {
        put(d.path(), &format!("bad{i}.red.json"), "nope");
    }
    let r = read_tdd_proofs(d.path());
    assert_eq!(r.bad_lines, 12);
    let why = undet_reason(&r);
    assert!(why.contains("12"), "{why}");
    assert!(why.contains(d.path().to_str().unwrap()));
}

// ---- 5 ----
#[test]
fn body_text_does_not_leak() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "t.red.json", &red("t", Some("auth-0")));
    put(d.path(), "t.green.json", &green("t"));
    let r = read_tdd_proofs(d.path());
    let dump = format!("{:?}", known(&r).observations);
    for s in ["SECRETCMD", "SECRETTAIL", "SECRETPATH"] {
        assert!(!dump.contains(s), "{s} leaked: {dump}");
    }
}

// ---- 6 ----
#[test]
fn reading_twice_is_deterministic() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "t.red.json", &red("t", Some("auth-0")));
    put(d.path(), "t.green.json", &green("t"));
    let a = read_tdd_proofs(d.path());
    let b = read_tdd_proofs(d.path());
    assert_eq!(known(&a), known(&b));
    assert_eq!(a.bad_lines, b.bad_lines);
}

// ---- 7 ----
#[test]
fn find_with_unreadable_tdd_and_known_nomatch_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let tdd = read_tdd_proofs(&d.path().join("missing"));
    let other = read_usage_log(d.path());
    let _ = other; // usage dir may be Undetermined; use a tdd Known source instead
    let known_tdd = {
        let k = tempfile::tempdir().unwrap();
        let r = read_tdd_proofs(k.path());
        (r, k)
    };
    let reports = [tdd, known_tdd.0];
    let out = find(&reports, |_| false);
    assert!(matches!(out, Determination::Undetermined(_)));
}

#[test]
fn find_all_known_no_match_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "t.red.json", &red("t", None));
    let reports = [read_tdd_proofs(d.path())];
    match find(&reports, |o| o.subject == "other") {
        Determination::Known(v) => assert!(v.is_empty()),
        Determination::Undetermined(u) => panic!("{}", u.as_str()),
    }
}
