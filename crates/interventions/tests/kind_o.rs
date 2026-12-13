//! Spec fde-delegate-all R6 (A13): `interventions record --kind O` records the
//! human's comment on a push review entry; `report` counts O; unknown kinds
//! still exit non-zero.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::run;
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
fn record_kind_o_is_counted_as_o_by_report() {
    let d = tempfile::tempdir().unwrap();
    let r = run(d.path(), &["record", "--kind", "O", "--note", "X"], None);
    assert_eq!(
        r.status.code(),
        Some(0),
        "record --kind O must succeed; stderr: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    let (code, v, out) = report_json(d.path());
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(v["complete"], true, "{out}");
    assert_eq!(v["total"], 1, "{out}");
    assert_eq!(count(&v, "O"), Some(1), "O must be counted: {out}");
}

#[test]
fn record_kind_o_accepts_ref_and_counts_twice() {
    let d = tempfile::tempdir().unwrap();
    for args in [
        vec!["record", "--kind", "O", "--note", "X"],
        vec!["record", "--kind", "O", "--note", "Y", "--ref", "abc123"],
    ] {
        let r = run(d.path(), &args, None);
        assert_eq!(
            r.status.code(),
            Some(0),
            "{args:?}; stderr: {}",
            String::from_utf8_lossy(&r.stderr)
        );
    }
    let (code, v, out) = report_json(d.path());
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(count(&v, "O"), Some(2), "{out}");
}

#[test]
fn record_unknown_kind_z_exits_nonzero() {
    let d = tempfile::tempdir().unwrap();
    let r = run(d.path(), &["record", "--kind", "Z", "--note", "X"], None);
    assert_ne!(r.status.code(), Some(0), "unknown kind Z must be refused");
    assert_ne!(r.status.code(), None);
    // and nothing was recorded
    let (_c, v, out) = report_json(d.path());
    assert_ne!(count(&v, "Z"), Some(1), "{out}");
}
