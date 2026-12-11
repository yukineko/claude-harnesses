#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 (harness-wave1): `usage_log::record_verdict` records a gate's Deny/Ask
//! with an optional rule id. Invalid rules are `Err` and write nothing (they
//! are not silently dropped to a rule-less line). `rule: None` keeps the
//! existing 7-key schema (the `rule` key is OMITTED, not null — pinned here
//! because `usage_log_writer.rs::t1` asserts the exact 7-key set).
//!
//! The usage dir comes from `HARNESS_USAGE_DIR`, which is process-global, so
//! every test takes `ENV_LOCK` and uses its own tempdir.

use harness_core::usage_log::{record_verdict, Kind, Outcome};
use std::path::Path;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Run `f` with HARNESS_USAGE_DIR = a fresh tempdir; return the parsed lines.
fn with_usage_dir<T>(f: impl FnOnce() -> T) -> (T, Vec<serde_json::Value>, tempfile::TempDir) {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HARNESS_USAGE_DIR", tmp.path());
    let r = f();
    std::env::remove_var("HARNESS_USAGE_DIR");
    let lines = read_all(tmp.path());
    (r, lines, tmp)
}

fn read_all(dir: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            for l in std::fs::read_to_string(&p).unwrap().lines() {
                out.push(serde_json::from_str(l).unwrap_or_else(|e| panic!("bad line {l}: {e}")));
            }
        }
    }
    out
}

#[test]
fn deny_with_rule_adds_exactly_one_line() {
    let (r, lines, _t) = with_usage_dir(|| {
        record_verdict(Kind::Gate, "blastguard", Outcome::Deny, Some("rm.root"))
    });
    assert!(r.is_ok(), "record_verdict must be Ok, got error");
    assert_eq!(lines.len(), 1, "exactly one line: {lines:?}");
    let o = lines[0].as_object().unwrap();
    assert_eq!(o["outcome"], "deny");
    assert_eq!(o["rule"], "rm.root");
    assert_eq!(o["name"], "blastguard");
    assert_eq!(o["kind"], "gate");
}

#[test]
fn ask_with_rule_is_outcome_ask() {
    let (r, lines, _t) =
        with_usage_dir(|| record_verdict(Kind::Gate, "blastguard", Outcome::Ask, Some("rm.root")));
    assert!(r.is_ok());
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["outcome"], "ask");
    assert_eq!(lines[0]["rule"], "rm.root");
}

#[test]
fn two_calls_append_two_lines() {
    let (_, lines, _t) = with_usage_dir(|| {
        record_verdict(Kind::Gate, "blastguard", Outcome::Deny, Some("a.b")).unwrap();
        record_verdict(Kind::Gate, "blastguard", Outcome::Ask, Some("c.d")).unwrap();
    });
    assert_eq!(lines.len(), 2, "append-only: {lines:?}");
}

fn assert_rejected(rule: &str) {
    let (r, lines, _t) =
        with_usage_dir(|| record_verdict(Kind::Gate, "blastguard", Outcome::Deny, Some(rule)));
    assert!(r.is_err(), "rule {rule:?} must be Err");
    assert!(
        lines.is_empty(),
        "rule {rule:?} must write NO line (not even a rule-less one): {lines:?}"
    );
}

#[test]
fn rule_with_space_is_err_and_writes_nothing() {
    assert_rejected("rm root");
}

#[test]
fn rule_with_tab_or_newline_is_err_and_writes_nothing() {
    assert_rejected("rm\troot");
    assert_rejected("rm.root\n");
}

#[test]
fn empty_rule_is_err_and_writes_nothing() {
    assert_rejected("");
}

#[test]
fn rule_of_65_bytes_is_err_and_writes_nothing() {
    assert_rejected(&"a".repeat(65));
}

#[test]
fn rule_of_64_bytes_is_accepted() {
    let rule = "a".repeat(64);
    let (r, lines, _t) =
        with_usage_dir(|| record_verdict(Kind::Gate, "blastguard", Outcome::Deny, Some(&rule)));
    assert!(r.is_ok(), "64 bytes is the Token maximum");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["rule"], rule.as_str());
}

#[test]
fn rule_none_keeps_the_existing_seven_key_schema() {
    let (r, lines, _t) =
        with_usage_dir(|| record_verdict(Kind::Gate, "blastguard", Outcome::Deny, None));
    assert!(r.is_ok());
    assert_eq!(lines.len(), 1);
    let keys: std::collections::BTreeSet<&str> = lines[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let expected: std::collections::BTreeSet<&str> =
        ["v", "ts", "kind", "name", "sub", "outcome", "session"]
            .into_iter()
            .collect();
    assert_eq!(keys, expected, "rule=None must omit the `rule` key");
    assert_eq!(lines[0]["outcome"], "deny");
    assert_eq!(lines[0]["v"], 1);
}
