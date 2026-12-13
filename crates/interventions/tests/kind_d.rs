//! Spec untestable-judgment R1: `interventions record --kind D` records an
//! AI judgment (a reversible, untestable decision); an empty or missing note is
//! refused with nothing written; `report --json` counts D.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::{records, run};
use serde_json::Value;

fn report_json(dir: &std::path::Path) -> (Option<i32>, Value, String) {
    let o = run(dir, &["report", "--json"], None);
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
    (o.status.code(), v, out)
}

fn count(v: &Value, kind: &str) -> Option<i64> {
    for key in ["counts", "by_kind", "kinds"] {
        if let Some(n) = v[key][kind].as_i64() {
            return Some(n);
        }
    }
    v[kind].as_i64()
}

#[test]
fn record_kind_d_with_note_succeeds_and_row_has_kind_d() {
    let d = tempfile::tempdir().unwrap();
    let r = run(
        d.path(),
        &["record", "--kind", "D", "--note", "chose A: reversible"],
        None,
    );
    assert_eq!(
        r.status.code(),
        Some(0),
        "record --kind D must succeed; stderr: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    let rows = records(d.path());
    assert_eq!(rows.len(), 1, "exactly one row: {rows:?}");
    assert_eq!(rows[0]["kind"], "D", "{:?}", rows[0]);
    assert_eq!(
        rows[0]["detail"]["note"], "chose A: reversible",
        "{:?}",
        rows[0]
    );
}

#[test]
fn record_kind_d_with_empty_note_is_refused_and_writes_nothing() {
    for note in ["", "   "] {
        let d = tempfile::tempdir().unwrap();
        let r = run(d.path(), &["record", "--kind", "D", "--note", note], None);
        assert_ne!(
            r.status.code(),
            Some(0),
            "empty note {note:?} must be refused"
        );
        assert_ne!(r.status.code(), None);
        assert!(records(d.path()).is_empty(), "nothing may be written");
    }
}

#[test]
fn record_kind_d_without_note_is_refused_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let r = run(d.path(), &["record", "--kind", "D"], None);
    assert_ne!(r.status.code(), Some(0), "missing note must be refused");
    assert!(records(d.path()).is_empty(), "nothing may be written");
}

#[test]
fn report_json_counts_d() {
    let d = tempfile::tempdir().unwrap();
    for note in ["one", "two"] {
        let r = run(d.path(), &["record", "--kind", "D", "--note", note], None);
        assert_eq!(
            r.status.code(),
            Some(0),
            "record --kind D must succeed; stderr: {}",
            String::from_utf8_lossy(&r.stderr)
        );
    }
    let (code, v, out) = report_json(d.path());
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(count(&v, "D"), Some(2), "D must be counted: {out}");
}
