// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4446d946 (RED): while a target is unratified, `fde gate` denies the
//! session-master's lone `fde run handover --to <SESSION>`, so a target left by
//! a stale session cannot be taken over. Who may hand over is judged by the
//! `fde` binary itself (owner / session-master).
//!
//! Proves: the gate's decision for the two lone forms. Does not prove: the
//! handover itself, or that other sessions are refused. A lone
//! `fde status <target>` was already allowed when this was written.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::{fde_bin, pretooluse_payload, show, stdout, Engagement, TempPlace};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MASTER: &str = "sess-m";

/// An unratified target whose repo group names [`MASTER`] as session-master.
fn unratified_with_master() -> (Engagement, TempPlace) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let home = TempPlace::new("fde-4446-master-");
    let common_dir = std::fs::canonicalize(e.root().join(".git")).unwrap();
    let key: String = Sha256::digest(common_dir.to_str().unwrap().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = home.path.join("groups").join(&key[..16]);
    std::fs::create_dir_all(&dir).unwrap();
    let body = json!({"master": MASTER, "sessions": {}, "queue": []});
    std::fs::write(dir.join("state.json"), body.to_string()).unwrap();
    (e, home)
}

/// The gate's decision for `cmd` run by the session-master from `cwd`.
fn assert_allowed_for_master(e: &Engagement, home: &TempPlace, cwd: &Path, cmd: &str) {
    let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }))
        .replace("fde-hook-gate-test", MASTER);
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("SESSION_MASTER_HOME", &home.path)
        .env("CLAUDE_CODE_SESSION_ID", MASTER)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("gate runs");
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("gate output is not JSON ({err}): {}", show(&out)));
    assert_eq!(
        v["hookSpecificOutput"]["permissionDecision"].as_str(),
        Some("allow"),
        "the session-master's lone `{cmd}` must be allowed: {}",
        show(&out)
    );
}

#[test]
#[ignore = "backlog 4446d946: RED until fixed"]
fn master_lone_handover_inside_unratified_target_is_allowed() {
    let (e, home) = unratified_with_master();
    let root = e.root().to_path_buf();
    assert_allowed_for_master(&e, &home, &root, "fde run handover --to sess-c");
}

#[test]
#[ignore = "backlog 4446d946: RED until fixed"]
fn master_lone_handover_naming_unratified_target_is_allowed() {
    let (e, home) = unratified_with_master();
    let cwd = e.spec_dir.path.clone();
    let cmd = format!("fde run handover {} --to sess-c", e.root().display());
    assert_allowed_for_master(&e, &home, &cwd, &cmd);
}
