#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests for `harness_core::optimizer::ledger::read_backlog_done`
//! (S3-O1 slice 2). Written from the contract, not from the implementation.

use std::path::Path;

use chrono::{TimeZone, Utc};
use harness_core::optimizer::ledger::{
    find, read_backlog_done, read_usage_log, SourceData, SourceId, SourceReport,
};
use harness_core::verdict::Determination;

fn write(dir: &Path, body: &str) -> std::path::PathBuf {
    let p = dir.join("tasks.done.toml");
    std::fs::write(&p, body).unwrap();
    p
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

fn row(id: &str, status: &str, updated: i64, reason: Option<&str>) -> String {
    let mut s = format!(
        "[[task]]\nid = \"{id}\"\ntitle = \"TITLE_MARK\"\nproject = \"/PROJECT_MARK\"\nproject_unresolved = false\ntags = [\"p2\"]\ntouched_files = []\nstatus = \"{status}\"\nnotes = \"NOTES_MARK\"\ncreated_at = 1789279099\nupdated_at = {updated}\nweight = 0.0\nrev = 0\n"
    );
    if let Some(r) = reason {
        s.push_str(&format!(
            "\n[task.closure]\nreason = \"{r}\"\ncmd = \"CMD_MARK\"\n"
        ));
    }
    s.push('\n');
    s
}

// ---- 1 ----
#[test]
fn missing_file_is_undetermined_with_no_bad_lines() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("nope.toml");
    let r = read_backlog_done(&p);
    assert_eq!(r.source, SourceId::BacklogDone);
    assert_eq!(r.path, p);
    assert_eq!(r.bad_lines, 0);
    undet_reason(&r);
}

#[test]
fn unreadable_path_directory_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let r = read_backlog_done(d.path());
    assert_eq!(r.bad_lines, 0);
    undet_reason(&r);
}

// ---- 2 ----
#[test]
fn unparseable_toml_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "[[task\nid = = =\n");
    let r = read_backlog_done(&p);
    assert_eq!(r.source, SourceId::BacklogDone);
    undet_reason(&r);
}

// ---- 3 ----
#[test]
fn empty_file_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "");
    let r = read_backlog_done(&p);
    assert_eq!(r.bad_lines, 0);
    assert!(known(&r).observations.is_empty());
}

#[test]
fn toml_without_task_key_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "other = 1\n[meta]\nx = \"y\"\n");
    let r = read_backlog_done(&p);
    assert_eq!(r.bad_lines, 0);
    assert!(known(&r).observations.is_empty());
}

// ---- 4 ----
#[test]
fn task_not_an_array_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "task = 3\n");
    let r = read_backlog_done(&p);
    undet_reason(&r);
}

// ---- 5 ----
#[test]
fn good_rows_map_to_observations_in_file_order() {
    let d = tempfile::tempdir().unwrap();
    let body = format!(
        "{}{}{}",
        row("d65da48d", "done", 1790984954, Some("fixed")),
        row("aaaa0001", "cancelled", 1790000000, None),
        row("bbbb0002", "done", 1791000000, Some("already-fixed")),
    );
    let p = write(d.path(), &body);
    let r = read_backlog_done(&p);
    assert_eq!(r.source, SourceId::BacklogDone);
    assert_eq!(r.path, p);
    assert_eq!(r.bad_lines, 0);
    let obs = &known(&r).observations;
    assert_eq!(obs.len(), 3);
    let o = &obs[0];
    assert_eq!(o.source, SourceId::BacklogDone);
    assert_eq!(o.kind, "backlog");
    assert_eq!(o.subject, "d65da48d");
    assert_eq!(o.event, "done");
    assert_eq!(o.ts, Utc.timestamp_opt(1790984954, 0).unwrap());
    assert_eq!(o.sub.as_deref(), Some("fixed"));
    assert_eq!(o.original_event, None);
    assert_eq!(o.session, None);
    assert_eq!(obs[1].subject, "aaaa0001");
    assert_eq!(obs[1].event, "cancelled");
    assert_eq!(obs[1].sub, None);
    assert_eq!(obs[1].ts, Utc.timestamp_opt(1790000000, 0).unwrap());
    assert_eq!(obs[2].subject, "bbbb0002");
    assert_eq!(obs[2].sub.as_deref(), Some("already-fixed"));
}

// ---- 6 ----
fn assert_one_bad_makes_undetermined(bad: &str) {
    let d = tempfile::tempdir().unwrap();
    let body = format!(
        "{}{}",
        row("good0001", "done", 1790984954, Some("fixed")),
        bad
    );
    let p = write(d.path(), &body);
    let r = read_backlog_done(&p);
    assert_eq!(r.bad_lines, 1, "bad row: {bad}");
    let why = undet_reason(&r);
    assert!(why.contains('1'), "reason must contain count: {why}");
    assert!(
        why.contains(p.to_str().unwrap()),
        "reason must contain path: {why}"
    );
}

#[test]
fn bad_row_missing_id() {
    assert_one_bad_makes_undetermined("[[task]]\nstatus = \"done\"\nupdated_at = 1790984954\n");
}
#[test]
fn bad_row_missing_status() {
    assert_one_bad_makes_undetermined("[[task]]\nid = \"x1\"\nupdated_at = 1790984954\n");
}
#[test]
fn bad_row_missing_updated_at() {
    assert_one_bad_makes_undetermined("[[task]]\nid = \"x1\"\nstatus = \"done\"\n");
}
#[test]
fn bad_row_id_wrong_type() {
    assert_one_bad_makes_undetermined(
        "[[task]]\nid = 5\nstatus = \"done\"\nupdated_at = 1790984954\n",
    );
}
#[test]
fn bad_row_status_wrong_type() {
    assert_one_bad_makes_undetermined(
        "[[task]]\nid = \"x1\"\nstatus = 1\nupdated_at = 1790984954\n",
    );
}
#[test]
fn bad_row_updated_at_wrong_type() {
    assert_one_bad_makes_undetermined(
        "[[task]]\nid = \"x1\"\nstatus = \"done\"\nupdated_at = \"1790984954\"\n",
    );
}
#[test]
fn bad_row_empty_id() {
    assert_one_bad_makes_undetermined(
        "[[task]]\nid = \"\"\nstatus = \"done\"\nupdated_at = 1790984954\n",
    );
}
#[test]
fn bad_row_updated_at_zero() {
    assert_one_bad_makes_undetermined(&row("x1", "done", 0, None));
}
#[test]
fn bad_row_updated_at_negative() {
    assert_one_bad_makes_undetermined(&row("x1", "done", -5, None));
}
#[test]
fn bad_row_status_pending() {
    assert_one_bad_makes_undetermined(&row("x1", "pending", 1790984954, None));
}
#[test]
fn bad_row_status_failed() {
    assert_one_bad_makes_undetermined(&row("x1", "failed", 1790984954, None));
}
#[test]
fn bad_row_status_unknown() {
    assert_one_bad_makes_undetermined(&row("x1", "weird", 1790984954, None));
}
#[test]
fn bad_row_closure_without_reason() {
    assert_one_bad_makes_undetermined(
        "[[task]]\nid = \"x1\"\nstatus = \"done\"\nupdated_at = 1790984954\n\n[task.closure]\ncmd = \"c\"\n",
    );
}
#[test]
fn bad_row_closure_reason_not_string() {
    assert_one_bad_makes_undetermined(
        "[[task]]\nid = \"x1\"\nstatus = \"done\"\nupdated_at = 1790984954\n\n[task.closure]\nreason = 7\n",
    );
}
#[test]
fn bad_row_element_not_a_table() {
    let d = tempfile::tempdir().unwrap();
    let body = "task = [1, \"s\", { id = \"inl1\", status = \"done\", updated_at = 1790984954 }]\n";
    let p = write(d.path(), body);
    let r = read_backlog_done(&p);
    assert_eq!(r.bad_lines, 2, "two non-table elements");
    let why = undet_reason(&r);
    assert!(why.contains('2'));
    assert!(why.contains(p.to_str().unwrap()));
}

#[test]
fn multiple_bad_rows_are_counted_decimal() {
    let d = tempfile::tempdir().unwrap();
    let mut body = row("good0001", "done", 1790984954, None);
    for i in 0..12 {
        body.push_str(&row(&format!("bad{i}"), "pending", 1790984954, None));
    }
    let p = write(d.path(), &body);
    let r = read_backlog_done(&p);
    assert_eq!(r.bad_lines, 12);
    let why = undet_reason(&r);
    assert!(why.contains("12"), "{why}");
    assert!(why.contains(p.to_str().unwrap()));
}

// ---- 7 ----
#[test]
fn body_text_does_not_leak_into_observation() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), &row("d1", "done", 1790984954, Some("fixed")));
    let r = read_backlog_done(&p);
    let o = &known(&r).observations[0];
    for f in [
        o.kind.as_str(),
        o.subject.as_str(),
        o.event.as_str(),
        o.sub.as_deref().unwrap_or(""),
    ] {
        for m in ["TITLE_MARK", "NOTES_MARK", "PROJECT_MARK", "CMD_MARK"] {
            assert!(!f.contains(m), "{m} leaked into {f}");
        }
    }
}

// ---- 8 ----
#[test]
fn reading_twice_is_deterministic() {
    let d = tempfile::tempdir().unwrap();
    let body = format!(
        "{}{}",
        row("a1", "done", 1790984954, Some("fixed")),
        row("a2", "cancelled", 1790984955, None)
    );
    let p = write(d.path(), &body);
    let r1 = read_backlog_done(&p);
    let r2 = read_backlog_done(&p);
    assert_eq!(known(&r1).observations, known(&r2).observations);
}

// ---- 9 ----
fn empty_known_usage() -> SourceReport {
    let d = tempfile::tempdir().unwrap();
    // An existing, empty day file makes the usage reader Known(empty).
    let _ = d;
    let dir = tempfile::tempdir().unwrap();
    let r = read_usage_log(dir.path());
    // Fall back: if the usage reader treats an empty dir as Undetermined we
    // fabricate a Known source from an empty backlog file instead.
    if matches!(r.result, Determination::Known(_)) {
        return r;
    }
    let p = dir.path().join("empty.toml");
    std::fs::write(&p, "").unwrap();
    read_backlog_done(&p)
}

#[test]
fn find_unreadable_backlog_plus_known_no_match_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let bad = read_backlog_done(&d.path().join("missing.toml"));
    let ok = empty_known_usage();
    assert!(matches!(ok.result, Determination::Known(_)));
    let res = find(&[bad, ok], |_| true);
    assert!(matches!(res, Determination::Undetermined(_)));
}

#[test]
fn find_all_known_no_match_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), &row("a1", "done", 1790984954, Some("fixed")));
    let r = read_backlog_done(&p);
    match find(&[r], |o| o.subject == "nonexistent") {
        Determination::Known(v) => assert!(v.is_empty()),
        Determination::Undetermined(u) => panic!("expected Known(empty): {}", u.as_str()),
    }
}

#[test]
fn find_matches_backlog_observation() {
    let d = tempfile::tempdir().unwrap();
    let body = format!(
        "{}{}",
        row("a1", "done", 1790984954, Some("fixed")),
        row("a2", "cancelled", 1790984955, None)
    );
    let p = write(d.path(), &body);
    let r = read_backlog_done(&p);
    match find(&[r], |o| o.kind == "backlog" && o.subject == "a2") {
        Determination::Known(v) => {
            assert_eq!(v.len(), 1);
            assert_eq!(v[0].event, "cancelled");
        }
        Determination::Undetermined(u) => panic!("expected Known: {}", u.as_str()),
    }
}
