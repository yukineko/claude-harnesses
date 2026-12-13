// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 1 (docs/DESIGN-fde-stage4-sources.md): `hypothesis add
//! --measure-cmd CMD` stores a measurement command on the record.
//!
//! INTERFACE ASSUMPTIONS: the record field is named `measure_cmd` (in
//! `hypotheses.toml` and as a key of each `list --json` element); a record
//! without the command shows it as JSON `null` or an absent key. The exit code of
//! a refused (empty) command is not fixed, but the refusal must NOT be the clap
//! "unexpected argument" usage error (that would only mean the flag is missing).
//!
//! NOT proven here: that the command actually measures anything (design
//! "そのテストが証明しないこと"). Everything runs against an isolated temp HOME.

use std::path::PathBuf;
use std::process::{Command, Output};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hypothesis-s4p1-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hyp(home: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hypothesis"))
        .args(args)
        .env("HOME", home)
        .output()
        .expect("binary runs")
}

fn out(o: &Output) -> String {
    format!(
        "exit={:?} stdout={} stderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn list_json(home: &PathBuf) -> Vec<serde_json::Value> {
    let o = hyp(home, &["list", "--json"]);
    assert_eq!(o.status.code(), Some(0), "list --json: {}", out(&o));
    serde_json::from_slice::<serde_json::Value>(&o.stdout)
        .expect("list --json is JSON")
        .as_array()
        .expect("array")
        .clone()
}

fn store_file(home: &PathBuf) -> PathBuf {
    home.join(".hypothesis").join("hypotheses.toml")
}

#[test]
#[ignore = "RED: stage-4 p1 `hypothesis add --measure-cmd` does not exist yet"]
fn add_measure_cmd_is_saved_and_listed() {
    let home = temp_home("save");
    let o = hyp(
        &home,
        &[
            "add",
            "ship the thing",
            "--measure-cmd",
            "cargo test -p demo --quiet",
        ],
    );
    assert_eq!(
        o.status.code(),
        Some(0),
        "add --measure-cmd must succeed: {}",
        out(&o)
    );
    let id = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    assert!(
        !id.is_empty(),
        "add must still print the new id: {}",
        out(&o)
    );

    let items = list_json(&home);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["id"], id.as_str(), "{items:?}");
    assert_eq!(
        items[0]["measure_cmd"], "cargo test -p demo --quiet",
        "list --json must show the stored measure_cmd verbatim: {items:?}"
    );
    let toml = std::fs::read_to_string(store_file(&home)).unwrap();
    assert!(
        toml.contains("cargo test -p demo --quiet"),
        "the command must be persisted in the store, not only echoed: {toml}"
    );
}

#[test]
#[ignore = "RED: stage-4 p1 `hypothesis add --measure-cmd` does not exist yet"]
fn measure_cmd_coexists_with_criteria_flags() {
    let home = temp_home("coexist");
    let o = hyp(
        &home,
        &[
            "add",
            "h",
            "--success",
            "activation >= 0.4",
            "--kill",
            "activation <= 0.2",
            "--measure-cmd",
            "echo 0.5",
        ],
    );
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let items = list_json(&home);
    assert_eq!(items[0]["measure_cmd"], "echo 0.5", "{items:?}");
}

fn assert_empty_refused(args: &[&str], tag: &str) {
    let home = temp_home(tag);
    let o = hyp(&home, args);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert_ne!(
        o.status.code(),
        Some(0),
        "an empty command must be refused: {}",
        out(&o)
    );
    assert!(
        !stderr.contains("unexpected argument") && !stderr.contains("unrecognized"),
        "the refusal must come from validating the value, not from the flag being unknown: {}",
        out(&o)
    );
    assert!(
        !stderr.trim().is_empty(),
        "a refusal states its reason: {}",
        out(&o)
    );
    // Nothing recorded: either no store at all, or an empty list.
    if store_file(&home).exists() {
        assert!(
            list_json(&home).is_empty(),
            "a refused add must record nothing"
        );
    }
}

#[test]
#[ignore = "RED: stage-4 p1 `hypothesis add --measure-cmd` does not exist yet"]
fn empty_measure_cmd_is_refused_and_records_nothing() {
    assert_empty_refused(&["add", "h", "--measure-cmd", ""], "empty");
}

#[test]
#[ignore = "RED: stage-4 p1 `hypothesis add --measure-cmd` does not exist yet"]
fn whitespace_only_measure_cmd_is_refused_and_records_nothing() {
    assert_empty_refused(&["add", "h", "--measure-cmd", "   \t "], "blank");
}

/// Guard (passes today, must keep passing): a store written before the field
/// existed still loads, and its record reports no measure_cmd.
#[test]
fn legacy_record_without_measure_cmd_still_loads() {
    let home = temp_home("legacy");
    std::fs::create_dir_all(home.join(".hypothesis")).unwrap();
    std::fs::write(
        store_file(&home),
        "[[hypotheses]]\nid = \"86021707\"\ntext = \"old\"\nstatus = \"open\"\nevidence = []\nassumptions = []\nconfidence = 0.5\ncreated_at = \"2026-12-13T23:02:16Z\"\nupdated_at = \"2026-12-13T23:02:16Z\"\n",
    )
    .unwrap();
    let items = list_json(&home);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["id"], "86021707");
    let m = items[0].get("measure_cmd");
    assert!(
        m.is_none() || m == Some(&serde_json::Value::Null),
        "a legacy record must report no measure_cmd, got {m:?}"
    );
}

/// Guard: a plain `add` (no flag) records no measure_cmd.
#[test]
fn add_without_measure_cmd_records_none() {
    let home = temp_home("plain");
    let o = hyp(&home, &["add", "plain"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let items = list_json(&home);
    let m = items[0].get("measure_cmd");
    assert!(
        m.is_none() || m == Some(&serde_json::Value::Null),
        "no flag, no command: {m:?}"
    );
}
