#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED: `overwatch ask-learn --hook` is a Stop hook. Claude Code parses a
//! hook's stdout as JSON, so in --hook mode stdout must be either empty or
//! exactly one JSON object line. Today `run()` (src/ask_learn.rs, the
//! `println!("ask-learn: allow: ...")` after the status.json write) prints a
//! plain-text summary line on a finished run even under --hook, which makes the
//! stdout invalid JSON and loses any `{"systemMessage": ...}` printed after it
//! (CLAUDE.md §1: silence is not an allowed degrade).
//!
//! Written by an independent test author (CLAUDE.md §2(a)). Black-box: spawns
//! the overwatch binary with a sandbox HOME. `asklearn::learned_dir()`
//! (crates/harness-core/src/asklearn.rs:417) is
//! `config::base_dir("blastguard").join("learned")`, i.e.
//! `$HOME/.blastguard/learned`; status.json lives there (ask_learn.rs:147).

#[path = "support/blastguard_bin.rs"]
mod blastguard_bin;

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Fx {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(root.join("blocks")).unwrap();
        std::fs::create_dir_all(root.join("projects").join("-tmp-fixture")).unwrap();
        std::fs::create_dir_all(root.join("learned")).unwrap();
        Fx {
            _tmp: tmp,
            root,
            home,
        }
    }
    fn learned_dir(&self) -> PathBuf {
        self.home.join(".blastguard").join("learned")
    }
}

/// An empty blocks.jsonl: nothing to learn, but the run still finishes
/// (Run::Done) and prints its summary line.
fn hook_run(f: &Fx) -> Output {
    let blocks = f.root.join("blocks").join("blocks.jsonl");
    std::fs::write(&blocks, "").unwrap();
    Command::new(env!("CARGO_BIN_EXE_overwatch"))
        .arg("ask-learn")
        .arg("--hook")
        .arg("--budget-secs")
        .arg("15")
        .arg("--blocks")
        .arg(&blocks)
        .arg("--projects")
        .arg(f.root.join("projects"))
        .arg("--table")
        .arg(f.root.join("learned").join("table.json"))
        .arg("--blastguard")
        .arg(blastguard_bin::blastguard_bin())
        .env("HOME", &f.home)
        .env("BLASTGUARD_BLOCK_LOG_DIR", f.root.join("blocks"))
        .env_remove("BLASTGUARD_LEARNED_TABLE")
        .stdin(Stdio::null())
        .output()
        .expect("spawn overwatch")
}

/// Every non-empty stdout line must parse as JSON; at most one line.
fn json_lines(out: &Output) -> Vec<Value> {
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(
        lines.len() <= 1,
        "--hook stdout must be empty or exactly one JSON line, got {} lines: {s:?}",
        lines.len()
    );
    lines
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap_or_else(|e| {
                panic!("--hook stdout line is not JSON ({e}): {l:?} (full stdout {s:?})")
            })
        })
        .collect()
}

#[test]
fn hook_run_that_finishes_prints_empty_or_one_json_object() {
    let f = Fx::new();
    let out = hook_run(&f);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for v in json_lines(&out) {
        assert!(v.is_object(), "stdout JSON must be an object: {v}");
    }
}

#[test]
fn hook_run_with_unwritable_status_json_reports_system_message_as_json() {
    let f = Fx::new();
    // status.json path is a directory: write_atomic cannot replace it.
    std::fs::create_dir_all(f.learned_dir().join("status.json")).unwrap();
    let out = hook_run(&f);
    assert_eq!(
        out.status.code(),
        Some(0),
        "hook mode exits 0; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let vals = json_lines(&out);
    assert_eq!(
        vals.len(),
        1,
        "a status.json write failure must surface as one systemMessage JSON line, got stdout {:?}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        vals[0].get("systemMessage").is_some(),
        "stdout JSON must carry systemMessage: {}",
        vals[0]
    );
}
