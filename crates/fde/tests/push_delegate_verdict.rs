#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 (fde-delegate-all): `fde push-grant --delegated --verdict FILE URL REF SHA`
//! is a SHAPE check of a model-written verdict. Written by a test author who did
//! not write the implementation. Run with `--features test-grant-dir`.

mod pd_support;
use pd_support::*;
use serde_json::{json, Value};

fn assert_refused(fx: &Fx, out: &std::process::Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    assert_eq!(fx.grant_count(), 0, "{what}: a grant file was written");
}

fn run_with(fx: &Fx, v: &Value) -> std::process::Output {
    let vp = fx.write_verdict(v);
    fx.delegated(&vp, URL, REF, &fx.sha.clone())
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn valid_verdict_writes_exactly_one_grant() {
    let fx = Fx::new();
    let out = fx.delegated_ok();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(fx.grant_count(), 1);
    let text = std::fs::read_to_string(fx.grant_path(&fx.sha, REF)).expect("grant at bound path");
    let g: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(g["remote_url"], URL);
    assert_eq!(g["remote_ref"], REF);
    assert_eq!(g["sha"], fx.sha.as_str());
    assert_eq!(g["issued_by"], "delegated");
    assert_eq!(g["author"], "implementer-a");
    assert_eq!(g["verifier"], "verifier-b");
    assert!(g["verdict_sha256"].as_str().is_some_and(|s| s.len() == 64));
    let (i, e) = (
        g["issued_at"].as_i64().unwrap(),
        g["expires_at"].as_i64().unwrap(),
    );
    assert_eq!(e - i, 3600);
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn decision_other_than_push_is_exit_1() {
    for d in [json!("refuse"), json!("ask"), json!("maybe"), Value::Null] {
        let fx = Fx::new();
        let mut v = fx.verdict();
        v["decision"] = d.clone();
        let out = run_with(&fx, &v);
        assert_refused(&fx, &out, 1, &format!("decision {d}"));
    }
    let fx = Fx::new();
    let mut v = fx.verdict();
    v.as_object_mut().unwrap().remove("decision");
    let out = run_with(&fx, &v);
    assert_refused(&fx, &out, 1, "decision absent");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn author_equal_or_empty_is_exit_1() {
    let fx = Fx::new();
    let mut v = fx.verdict();
    v["verifier"] = v["author"].clone();
    let out = run_with(&fx, &v);
    assert_refused(&fx, &out, 1, "author == verifier");
    for k in ["author", "verifier"] {
        let fx = Fx::new();
        let mut v = fx.verdict();
        v[k] = json!("");
        let out = run_with(&fx, &v);
        assert_refused(&fx, &out, 1, &format!("empty {k}"));
    }
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn empty_findings_is_exit_1() {
    let fx = Fx::new();
    let mut v = fx.verdict();
    v["findings"] = json!([]);
    let out = run_with(&fx, &v);
    assert_refused(&fx, &out, 1, "empty findings");
    let fx = Fx::new();
    let mut v = fx.verdict();
    v.as_object_mut().unwrap().remove("findings");
    let out = run_with(&fx, &v);
    assert_refused(&fx, &out, 1, "findings absent");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn unresolved_finding_of_each_status_is_exit_1() {
    for st in ["CONFIRMED", "UNVERIFIED", "REFUTED"] {
        let fx = Fx::new();
        let mut v = fx.verdict();
        v["findings"] = json!([{
            "id": "F1", "status": st, "claim": "c", "resolution": "", "refutation_evidence": ""
        }]);
        let out = run_with(&fx, &v);
        assert_refused(&fx, &out, 1, &format!("unresolved {st}"));
    }
    // one resolved finding does not excuse a second unresolved one
    let fx = Fx::new();
    let mut v = fx.verdict();
    v["findings"] = json!([
        {"id": "F1", "status": "CONFIRMED", "claim": "c", "resolution": "done", "refutation_evidence": ""},
        {"id": "F2", "status": "UNVERIFIED", "claim": "c", "resolution": "", "refutation_evidence": ""}
    ]);
    let out = run_with(&fx, &v);
    assert_refused(&fx, &out, 1, "mixed findings");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn refuted_with_evidence_is_resolved() {
    let fx = Fx::new();
    let mut v = fx.verdict();
    v["findings"] = json!([{
        "id": "F1", "status": "REFUTED", "claim": "c", "resolution": "",
        "refutation_evidence": "traced the path, unreachable because X"
    }]);
    let out = run_with(&fx, &v);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(fx.grant_count(), 1);
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn binding_fields_must_equal_the_arguments() {
    let other_sha = "a".repeat(40);
    let cases: [(&str, &str, Value); 3] = [
        (
            "remote_url",
            "url",
            json!("https://example.invalid/org/other.git"),
        ),
        ("ref", "ref", json!("refs/heads/dev")),
        ("sha", "sha", json!(other_sha)),
    ];
    for (key, what, val) in cases {
        let fx = Fx::new();
        let mut v = fx.verdict();
        v[key] = val;
        let out = run_with(&fx, &v);
        assert_refused(
            &fx,
            &out,
            1,
            &format!("verdict {what} differs from argument"),
        );
    }
}

#[test]
fn unreadable_or_unparseable_verdict_is_exit_2() {
    let fx = Fx::new();
    let p = fx.state.path.join("verdict.json");
    std::fs::write(&p, "{ not json").unwrap();
    let out = fx.delegated(&p, URL, REF, &fx.sha.clone());
    assert_refused(&fx, &out, 2, "unparseable verdict");

    let fx = Fx::new();
    let missing = fx.state.path.join("nope.json");
    let out = fx.delegated(&missing, URL, REF, &fx.sha.clone());
    assert_refused(&fx, &out, 2, "missing verdict file");
}

#[test]
fn without_delegated_flag_exit_1() {
    let fx = Fx::new();
    let vp = fx.write_verdict(&fx.verdict());
    let out = fx.push_grant_args(&["--verdict", vp.to_str().unwrap(), URL, REF, &fx.sha.clone()]);
    assert_refused(&fx, &out, 1, "no --delegated");
    let out = fx.push_grant_args(&[URL, REF, &fx.sha.clone()]);
    assert_refused(&fx, &out, 1, "bare push-grant");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn review_entry_says_identity_is_self_declared() {
    let fx = Fx::new();
    let out = fx.delegated_ok();
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let log = fx.overwatch_log();
    assert!(
        log.contains("verifier identity self-declared"),
        "the review entry (overwatch record-finding argv) must carry the sentence; got: {log}"
    );
}
