//! Spec: docs/specs/interventions.md — `interventions report`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::{run, seed_line, seed_log};
use serde_json::Value;

fn report(dir: &std::path::Path) -> (Option<i32>, Value, String) {
    let o = run(dir, &["report", "--json"], None);
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let v = serde_json::from_str(&out).unwrap_or(Value::Null);
    (o.status.code(), v, out)
}

/// Count for `kind`: accepts `counts`/`by_kind` map or top-level kind keys.
fn count(v: &Value, kind: &str) -> Option<i64> {
    for key in ["counts", "by_kind", "kinds"] {
        if let Some(n) = v[key][kind].as_i64() {
            return Some(n);
        }
    }
    v[kind].as_i64()
}

#[test]
fn report_counts_by_kind_and_total_complete() {
    let d = tempfile::tempdir().unwrap();
    seed_log(
        d.path(),
        &[
            seed_line("H1"),
            seed_line("H1"),
            seed_line("H3"),
            seed_line("H5"),
        ],
    );
    let (code, v, out) = report(d.path());
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(v["complete"], true, "{out}");
    assert_eq!(v["total"], 4, "{out}");
    assert_eq!(count(&v, "H1"), Some(2), "{out}");
    assert_eq!(count(&v, "H3"), Some(1), "{out}");
    assert_eq!(count(&v, "H5"), Some(1), "{out}");
}

#[test]
fn report_with_broken_line_is_incomplete_exit2() {
    let d = tempfile::tempdir().unwrap();
    seed_log(d.path(), &[seed_line("H1"), "{broken json".to_string()]);
    let (code, v, out) = report(d.path());
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(v["complete"], false, "{out}");
}

#[test]
fn report_with_only_a_broken_line_never_claims_complete_zero() {
    let d = tempfile::tempdir().unwrap();
    seed_log(d.path(), &["{broken json".to_string()]);
    let (code, v, out) = report(d.path());
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(v["complete"], false, "{out}");
}

#[test]
fn report_with_write_failure_is_incomplete_exit2() {
    let d = tempfile::tempdir().unwrap();
    seed_log(d.path(), &[seed_line("H1")]);
    std::fs::write(
        d.path().join("write-failures"),
        "disk full while recording\n",
    )
    .unwrap();
    let (code, v, out) = report(d.path());
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(v["complete"], false, "{out}");
}

#[test]
fn report_with_only_write_failure_and_no_records_is_not_complete_zero() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("write-failures"), "x\n").unwrap();
    let (code, v, out) = report(d.path());
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(v["complete"], false, "{out}");
}

#[test]
fn report_without_log_dir_is_zero_complete_exit0() {
    let d = tempfile::tempdir().unwrap();
    let (code, v, out) = report(d.path());
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(v["complete"], true, "{out}");
    assert_eq!(v["total"], 0, "{out}");
}
