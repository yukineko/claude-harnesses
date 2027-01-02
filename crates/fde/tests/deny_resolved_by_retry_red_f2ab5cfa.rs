// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog f2ab5cfa (decision fde-decide-b7400ac779a9): a gate deny that a later
//! successful call of the same program + subcommand with a shared non-flag
//! argument resolved must not block the stop; an unrelated success must not
//! resolve it. The rule is a recorded judgment; docs/specs/gate-block-to-issue.md
//! C2 does not state it yet.
//!
//! Does not prove: other resolution shapes, or how real transcripts differ from
//! these fixture lines.

mod common;

use std::fs;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, git, show, stdout, TempPlace};
use serde_json::{json, Value};

const HINT: &str = "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。";

fn bash(id: &str, command: &str, content: &str, is_error: bool) -> [Value; 2] {
    [
        json!({"type": "assistant", "isSidechain": false,
               "message": {"role": "assistant", "content": [
                   {"type": "tool_use", "id": id, "name": "Bash",
                    "input": {"command": command}}]}}),
        json!({"type": "user", "isSidechain": false,
               "message": {"role": "user", "content": [
                   {"type": "tool_result", "tool_use_id": id, "content": content,
                    "is_error": is_error}]}}),
    ]
}

/// `fde stop-gate` over one human turn: a denied compound, then `retry` succeeds.
fn stop_after(retry: &str) -> Output {
    let repo = TempPlace::new("fde-f2ab-repo-");
    git(&repo.path, &["init", "-q"]);
    let state = TempPlace::new("fde-f2ab-state-");
    let home = TempPlace::new("fde-f2ab-home-");

    let mut lines = vec![
        json!({"type": "user", "isSidechain": false, "promptSource": "typed",
        "origin": {"kind": "human"},
        "message": {"role": "user", "content": "作業を進めて"}}),
    ];
    let deny = format!("PreToolUse:Bash hook error: fde: denied. {HINT}");
    lines.extend(bash(
        "t1",
        "cd /tmp && fde status /srv/zz-target",
        &deny,
        true,
    ));
    lines.extend(bash("t2", retry, "ok", false));
    let transcript = home.path.join("transcript.jsonl");
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    fs::write(&transcript, body).unwrap();

    let payload = json!({"session_id": "f2ab5cfa-session", "hook_event_name": "Stop",
        "cwd": repo.path, "stop_hook_active": false,
        "transcript_path": transcript});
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
    child.wait_with_output().expect("wait fde stop-gate")
}

fn blocks(out: &Output) -> bool {
    assert_eq!(code(out), Some(0), "exit 0: {}", show(out));
    let text = stdout(out);
    if text.trim().is_empty() {
        return false;
    }
    let v: Value = serde_json::from_str(text.trim()).expect("stdout is JSON");
    v["decision"] == "block"
}

#[test]
fn unrelated_success_does_not_resolve_the_deny() {
    let out = stop_after("ls /srv/other");
    assert!(blocks(&out), "must block: {}", show(&out));
}

#[test]
#[ignore = "backlog RED: a deny resolved by a later successful standalone retry still blocks the stop"]
fn successful_standalone_retry_resolves_the_deny() {
    let out = stop_after("fde status /srv/zz-target");
    assert!(
        !blocks(&out),
        "resolved deny must not block: {}",
        show(&out)
    );
}
