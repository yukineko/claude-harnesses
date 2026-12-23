// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t15 R1: a requirement may carry `kind = "guard"`; any other value is
//! undeterminable (exit 2, nothing registered), and a ratified spec whose
//! bytes hold an invalid `kind` makes report / evidence verify / evidence pass
//! exit 2.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.

mod common;

use std::fs;
use std::path::PathBuf;

use common::{changed_files, code, parse_resolved, show, snapshot_files, stderr, Engagement};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// A one-requirement spec; `kind` is a raw TOML value (None = key absent).
fn spec_text(kind: Option<&str>) -> String {
    let mut s = String::from(
        "[spec]\nid = \"fixture\"\ntitle = \"fixture spec\"\n\n[[requirement]]\nid = \"R1\"\nstatement = \"statement of R1\"\nacceptance = [\"observable for R1\"]\n",
    );
    if let Some(k) = kind {
        s.push_str(&format!("kind = {k}\n"));
    }
    s
}

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn registered(e: &Engagement) -> bool {
    target_dir(e).join("registration.json").exists()
}

fn begin_with(kind: Option<&str>) -> (Engagement, std::process::Output) {
    let e = Engagement::new(&[("R1", "placeholder")]);
    fs::write(&e.spec, spec_text(kind)).unwrap();
    let out = e.fde(&["begin", "--spec", e.spec_str()]);
    (e, out)
}

#[test]
fn begin_accepts_kind_guard() {
    let (e, out) = begin_with(Some("\"guard\""));
    assert_eq!(code(&out), Some(0), "kind = guard: {}", show(&out));
    assert!(registered(&e), "kind = guard must register");
}

#[test]
fn begin_accepts_spec_without_kind_as_before() {
    let (e, out) = begin_with(None);
    assert_eq!(code(&out), Some(0), "no kind: {}", show(&out));
    assert!(registered(&e), "no kind must register");
}

#[test]
fn begin_rejects_invalid_kind_with_exit_2_and_registers_nothing() {
    for bad in ["\"other\"", "1", "[\"guard\"]", "\"Guard\"", "\"\"", "true"] {
        let (e, _) = {
            let e = Engagement::new(&[("R1", "placeholder")]);
            fs::write(&e.spec, spec_text(Some(bad))).unwrap();
            (e, ())
        };
        let before = snapshot_files(&e.state.path);
        let out = e.fde(&["begin", "--spec", e.spec_str()]);
        assert_eq!(
            code(&out),
            Some(2),
            "kind = {bad}: begin must exit 2: {}",
            show(&out)
        );
        assert!(
            !stderr(&out).trim().is_empty(),
            "kind = {bad}: a reason on stderr: {}",
            show(&out)
        );
        assert!(
            !registered(&e),
            "kind = {bad}: registration.json must not exist"
        );
        let after = snapshot_files(&e.state.path);
        assert!(
            changed_files(&e.state.path, &before, &after).is_empty(),
            "kind = {bad}: nothing may be registered"
        );
    }
}

/// Ratified engagement whose spec bytes are then replaced by an invalid-`kind`
/// spec, with the ratification fingerprint re-seeded so the bytes still count
/// as "the ratified bytes" (begin itself refuses such a spec).
fn ratified_with_invalid_kind(bad: &str) -> Engagement {
    let e = Engagement::new(&[("R1", "placeholder")]);
    fs::write(&e.spec, spec_text(None)).unwrap();
    e.begin();
    e.ratify();
    let bytes = spec_text(Some(bad)).into_bytes();
    fs::write(&e.spec, &bytes).unwrap();
    let path = target_dir(&e).join("ratification.json");
    let mut rat: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let hex: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    rat["fingerprint"] = json!(hex);
    fs::write(&path, serde_json::to_vec_pretty(&rat).unwrap()).unwrap();
    e
}

#[test]
fn ratified_spec_with_invalid_kind_is_undetermined_for_report_verify_pass() {
    for bad in ["\"other\"", "1", "[\"guard\"]"] {
        let e = ratified_with_invalid_kind(bad);
        let st = e.fde(&["status"]);
        assert_eq!(
            code(&st),
            Some(0),
            "kind = {bad}: control: seeded ratification must still read as ratified: {}",
            show(&st)
        );
        let report = e.fde(&["report"]);
        assert_eq!(
            code(&report),
            Some(2),
            "kind = {bad}: report: {}",
            show(&report)
        );
        let verify = e.fde(&["evidence", "verify"]);
        assert_eq!(
            code(&verify),
            Some(2),
            "kind = {bad}: evidence verify: {}",
            show(&verify)
        );
        let pass = e.fde(&["evidence", "pass", "--req", "R1", "--cmd", "true"]);
        assert_eq!(
            code(&pass),
            Some(2),
            "kind = {bad}: evidence pass: {}",
            show(&pass)
        );
    }
}
