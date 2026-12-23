// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-parallel: `fde run next` prints, besides `phase` and
//! `requirements`, a key `parallel` = {"red": [IDs], "green": [IDs]} holding the
//! requirements whose per-requirement phase is red / green, in spec order.
//! Run: `cargo test -p fde --test parallel_run_next`.
//!
//! The ledger is written directly (no test calls `fde evidence`, which cannot
//! nest a sandbox-exec), as tests/change_carry.rs does.

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use serde_json::{json, Value};

use common::{code, git, show, stdout, Engagement};

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = common::parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

/// Append a record of `kind` ("red"/"green") for `req` to the ledger.
fn seed(e: &Engagement, kind: &str, req: &str) {
    let dir = target_dir(e);
    let ledger_path = dir.join("evidence.json");
    let mut l: Value = match fs::read(&ledger_path) {
        Ok(b) => serde_json::from_slice(&b).unwrap(),
        Err(_) => json!({"schema": 3, "records": []}),
    };
    let rat: Value =
        serde_json::from_slice(&fs::read(dir.join("ratification.json")).unwrap()).unwrap();
    let head = git(e.root(), &["rev-parse", "HEAD"]).trim().to_string();
    let dirty = !git(
        e.root(),
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignored=no",
        ],
    )
    .trim()
    .is_empty();
    l["records"].as_array_mut().unwrap().push(json!({
        "fingerprint": rat["fingerprint"].as_str().unwrap(),
        "req": req, "kind": kind, "cmd": format!("test -f flag-{req}"),
        "exit_code": if kind == "red" { 1 } else { 0 },
        "head": head,
        "dirty": dirty,
        "ratified_head": rat["head"].as_str().unwrap(),
        "confinement": "undetected",
    }));
    fs::create_dir_all(&dir).unwrap();
    fs::write(&ledger_path, serde_json::to_vec_pretty(&l).unwrap()).unwrap();
}

fn next_out(e: &Engagement) -> Output {
    e.fde(&["run", "next"])
}

fn next_json(e: &Engagement) -> Value {
    let out = next_out(e);
    assert_eq!(code(&out), Some(0), "fde run next: {}", show(&out));
    serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("fde run next stdout is not JSON ({err}): {}", show(&out)))
}

fn parallel_of(v: &Value) -> Value {
    v.get("parallel")
        .unwrap_or_else(|| panic!("`parallel` key missing: {v}"))
        .clone()
}

#[test]
fn mixed_states_group_red_and_green_and_leave_report_out() {
    let e = Engagement::ratified(&[("R1", "a"), ("R2", "b"), ("R3", "c"), ("R4", "d")]);
    // R1: nothing recorded (red). R2: RED only (green). R3: RED+GREEN (report).
    // R4: nothing recorded (red).
    seed(&e, "red", "R2");
    seed(&e, "red", "R3");
    seed(&e, "green", "R3");
    let v = next_json(&e);
    assert_eq!(v["phase"], "red", "{v}");
    assert_eq!(
        parallel_of(&v),
        json!({"red": ["R1", "R4"], "green": ["R2"]}),
        "{v}"
    );
}

#[test]
fn all_red_lists_every_requirement_and_an_empty_green_group() {
    let e = Engagement::ratified(&[("R1", "a"), ("R2", "b")]);
    let v = next_json(&e);
    assert_eq!(
        parallel_of(&v),
        json!({"red": ["R1", "R2"], "green": []}),
        "{v}"
    );
}

#[test]
fn all_green_phase_lists_every_requirement_in_green_only() {
    let e = Engagement::ratified(&[("R1", "a"), ("R2", "b")]);
    seed(&e, "red", "R1");
    seed(&e, "red", "R2");
    let v = next_json(&e);
    assert_eq!(v["phase"], "green", "{v}");
    assert_eq!(
        parallel_of(&v),
        json!({"red": [], "green": ["R1", "R2"]}),
        "{v}"
    );
}

#[test]
fn all_report_prints_both_keys_empty() {
    let e = Engagement::ratified(&[("R1", "a"), ("R2", "b"), ("R3", "c")]);
    for r in ["R1", "R2", "R3"] {
        seed(&e, "red", r);
        seed(&e, "green", r);
    }
    let v = next_json(&e);
    assert_eq!(v["phase"], "report", "{v}");
    assert_eq!(parallel_of(&v), json!({"red": [], "green": []}), "{v}");
}

#[test]
fn arrays_follow_spec_order_not_sorted_and_output_is_byte_identical() {
    let e = Engagement::ratified(&[("R3", "c"), ("R1", "a"), ("R2", "b"), ("R4", "d")]);
    // R1 green-phase, R3/R2/R4 red-phase; spec order is R3, R1, R2, R4.
    seed(&e, "red", "R1");
    let first = next_out(&e);
    let second = next_out(&e);
    assert_eq!(code(&first), Some(0), "{}", show(&first));
    assert_eq!(first.stdout, second.stdout, "stdout must be byte-identical");
    let v: Value = serde_json::from_str(stdout(&first).trim()).unwrap();
    assert_eq!(
        parallel_of(&v),
        json!({"red": ["R3", "R2", "R4"], "green": ["R1"]}),
        "{v}"
    );
    let ids: Vec<&str> = v["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["R3", "R1", "R2", "R4"],
        "requirements order unchanged"
    );
}

#[test]
fn begin_and_ratify_phases_print_both_arrays_empty() {
    let e = Engagement::new(&[("R1", "a"), ("R2", "b")]);
    let v = next_json(&e);
    assert_eq!(v["phase"], "begin", "{v}");
    assert_eq!(parallel_of(&v), json!({"red": [], "green": []}), "{v}");
    e.begin();
    let v = next_json(&e);
    assert_eq!(v["phase"], "ratify", "{v}");
    assert_eq!(parallel_of(&v), json!({"red": [], "green": []}), "{v}");
}

#[test]
fn an_undetermined_ledger_is_exit_2_without_phase_and_without_parallel() {
    let e = Engagement::ratified(&[("R1", "a")]);
    seed(&e, "red", "R1");
    fs::write(target_dir(&e).join("evidence.json"), "{ this is not json").unwrap();
    let out = next_out(&e);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    let so = stdout(&out);
    assert!(!so.contains("\"phase\""), "{}", show(&out));
    assert!(!so.contains("\"parallel\""), "{}", show(&out));
}
