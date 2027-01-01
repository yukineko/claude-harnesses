// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 871b0662 (decision fde-decide-b7400ac779a9): a gate deny that is
//! followed, in the same turn, by a successful standalone rerun of the denied
//! work (same program + subcommand, same argument) is resolved, so
//! `fde stop-gate` must not block it as an unfiled deny. A deny followed only
//! by an unrelated success still blocks.
//!
//! Written by a test author independent of the implementer (CLAUDE.md 2(a)).

mod common;

use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use common::{code, fde_bin, git, show, stdout, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

const HINT: &str = "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。";

fn bash(id: &str, command: &str) -> Value {
    json!({"type": "assistant", "isSidechain": false,
           "message": {"role": "assistant", "content": [
               {"type": "tool_use", "id": id, "name": "Bash",
                "input": {"command": command}}]}})
}

fn result(id: &str, content: &str, is_error: bool) -> Value {
    json!({"type": "user", "isSidechain": false,
           "message": {"role": "user", "content": [
               {"type": "tool_result", "tool_use_id": id, "content": content,
                "is_error": is_error}]}})
}

/// A turn: `denied` is refused by a gate, then `later` runs successfully.
fn turn(denied: &str, later: &str) -> Vec<Value> {
    let text = format!("PreToolUse:Bash hook error: fde: compound command, denied。{HINT}");
    let mut refused = result("t1", &text, true);
    refused["toolUseResult"] = json!(format!("Error: {text}"));
    refused["toolDenialKind"] = json!("permission-rule");
    vec![
        json!({"type": "user", "isSidechain": false, "promptSource": "typed",
               "origin": {"kind": "human"},
               "message": {"role": "user", "content": "作業を進めて"}}),
        bash("t1", denied),
        refused,
        bash("t2", later),
        result("t2", "ok", false),
    ]
}

/// True when `fde stop-gate` blocks the stop for this transcript.
fn blocks(lines: &[Value]) -> bool {
    let repo = TempPlace::new("fde-871b-repo-");
    git(&repo.path, &["init", "-q"]);
    let state = TempPlace::new("fde-871b-state-");
    let home = TempPlace::new("fde-871b-home-");
    let transcript = home.path.join("transcript.jsonl");
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    fs::write(&transcript, body).unwrap();
    let payload = json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": false,
        "hook_event_name": "Stop",
        "cwd": repo.path,
        "transcript_path": transcript,
    });
    let mut child = Command::new(fde_bin())
        .current_dir(&repo.path)
        .arg("stop-gate")
        .env("HOME", &home.path)
        .env("FDE_STATE_DIR", &state.path)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde stop-gate");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait fde stop-gate");
    assert_eq!(code(&out), Some(0), "exit 0: {}", show(&out));
    let text = stdout(&out);
    if text.trim().is_empty() {
        return false;
    }
    let v: Value = serde_json::from_str(text.trim()).expect("one JSON value");
    v["decision"] == "block"
}

#[test]
fn guard_deny_followed_by_unrelated_success_still_blocks() {
    assert!(blocks(&turn("fde forget /work/t && echo done", "ls /tmp")));
}

#[test]
#[ignore = "backlog RED: 871b0662 a deny resolved by a standalone rerun still blocks Stop"]
fn deny_resolved_by_standalone_rerun_does_not_block() {
    let cases = [
        ("echo x && fde status /work/t", "fde status /work/t"),
        ("fde forget /work/t && echo done", "fde forget /work/t"),
        (
            "git fetch origin && fde push-grant --delegated /work/t",
            "fde push-grant --delegated /work/t",
        ),
    ];
    let still_blocked: Vec<&str> = cases
        .iter()
        .filter(|(denied, later)| blocks(&turn(denied, later)))
        .map(|(denied, _)| *denied)
        .collect();
    assert!(
        still_blocked.is_empty(),
        "resolved denies still block the stop: {still_blocked:?}"
    );
}
