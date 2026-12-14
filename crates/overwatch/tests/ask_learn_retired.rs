#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pins the retired state of `overwatch ask-learn` (user ruling 2026-12-14).
//!
//! blastguard no longer emits Ask (2026-12-08), so ask-learn has no input.

use std::path::PathBuf;
use std::process::Command;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn collect_commands(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, x) in m {
                if k == "command" {
                    if let Some(s) = x.as_str() {
                        out.push(s.to_string());
                    }
                }
                collect_commands(x, out);
            }
        }
        serde_json::Value::Array(a) => {
            for x in a {
                collect_commands(x, out);
            }
        }
        _ => {}
    }
}

#[test]
fn hooks_json_has_no_ask_learn_entry() {
    let path = manifest_dir().join("hooks/hooks.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut cmds = Vec::new();
    collect_commands(&json, &mut cmds);
    assert!(!cmds.is_empty(), "parsed no hook commands from {path:?}");
    let offenders: Vec<&String> = cmds.iter().filter(|c| c.contains("ask-learn")).collect();
    assert!(
        offenders.is_empty(),
        "ask-learn hook remains: {offenders:?}"
    );
}

#[test]
fn ask_learn_hook_subcommand_is_gone_and_does_not_block() {
    let out = Command::new(env!("CARGO_BIN_EXE_overwatch"))
        .args(["ask-learn", "--hook", "--budget-secs", "15"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "ask-learn --hook must exit non-zero");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("decision"),
        "retired hook must not emit a decision: {stdout}"
    );
}

#[test]
fn ask_learn_file_reds_subcommand_is_gone() {
    let out = Command::new(env!("CARGO_BIN_EXE_overwatch"))
        .args(["ask-learn", "file-reds"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "ask-learn file-reds must exit non-zero"
    );
}

#[test]
fn dodc3_table_has_no_ask_learn_row() {
    let path = manifest_dir().join("../harness-core/tests/dodc3_common/table.rs");
    let text = std::fs::read_to_string(&path).unwrap();
    let hits: Vec<&str> = text.lines().filter(|l| l.contains("ask-learn")).collect();
    assert!(
        hits.is_empty(),
        "dodc3 table still names ask-learn: {hits:?}"
    );
}
