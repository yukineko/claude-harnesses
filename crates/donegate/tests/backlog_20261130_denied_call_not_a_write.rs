// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! donegate false positive (2026-11-30): the stop gate scans the transcript's
//! Bash tool_use blocks (`harness_core::attribution::session_written_paths`,
//! which reads subagent sidechains too) and never looks at the matching
//! tool_result. A subagent Bash call that the blastguard PreToolUse hook
//! DENIED (tool_result `is_error` with content starting
//! "PreToolUse:Bash hook error: blastguard: ...") never executed, yet its
//! `cd $B/x && echo hi > f` (target not a literal path) made the whole scan
//! Undetermined -> donegate BLOCKED with
//! "whether the session wrote into <root> cannot be determined (... subagent
//! transcript: a Bash write follows a `cd` that cannot be resolved statically
//! ...)".
//!
//! Two readings (not decided here): (a) defect - a denied call never ran, so it
//! is not a write; (b) intended - the transcript cannot prove the denial.
//! They are distinguished by the tool_result's `is_error` + hook text, which
//! this fixture reproduces.
//!
//! Not covered: other denial shapes (user-rejected permission prompt, hook
//! "ask" outcomes); only the PreToolUse hook error text is exercised.

use harness_core::attribution::session_written_paths;
use harness_core::verdict::Determination;
use std::path::{Path, PathBuf};

fn line(v: serde_json::Value) -> String {
    let mut s = v.to_string();
    s.push('\n');
    s
}

/// Parent transcript at `<dir>/sess.jsonl` plus a sidechain at
/// `<dir>/sess/subagents/agent-1.jsonl` holding the Bash call and the given
/// tool_result.
fn transcript(dir: &Path, cwd: &Path, result: serde_json::Value) -> PathBuf {
    let parent = dir.join("sess.jsonl");
    std::fs::write(
        &parent,
        line(serde_json::json!({
            "type": "user", "message": {"role": "user", "content": "go"}
        })),
    )
    .unwrap();
    let side_dir = dir.join("sess").join("subagents");
    std::fs::create_dir_all(&side_dir).unwrap();
    let call = line(serde_json::json!({
        "parentUuid": "p", "isSidechain": true, "cwd": cwd.to_string_lossy(),
        "message": {"model": "claude-opus-5", "id": "m-1", "type": "message",
            "role": "assistant",
            "content": [{"type": "tool_use", "id": "t1", "name": "Bash",
                "input": {"command": "cd $B/x && echo hi > f"}}]}
    }));
    let res = line(serde_json::json!({
        "parentUuid": "p", "isSidechain": true, "cwd": cwd.to_string_lossy(),
        "type": "user",
        "message": {"role": "user", "content": [result]}
    }));
    std::fs::write(side_dir.join("agent-1.jsonl"), format!("{call}{res}")).unwrap();
    parent
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().canonicalize().unwrap().join("cwd");
    std::fs::create_dir_all(&cwd).unwrap();
    (tmp, cwd)
}

#[test]
#[ignore = "RED(pending-backlog-id): donegate counts a PreToolUse-denied (never executed) subagent Bash call as an undeterminable write"]
fn denied_subagent_bash_call_is_not_counted_as_a_write() {
    let (tmp, cwd) = fixture();
    let t = transcript(
        &tmp.path().canonicalize().unwrap(),
        &cwd,
        serde_json::json!({"type": "tool_result", "tool_use_id": "t1", "is_error": true,
            "content": "PreToolUse:Bash hook error: blastguard: denied instead of asked ..."}),
    );
    match session_written_paths(t.to_str().unwrap()) {
        Determination::Known(_) => {}
        Determination::Undetermined(why) => panic!(
            "a call whose tool_result is a PreToolUse hook error never ran, yet the scan is Undetermined: {}",
            why.as_str()
        ),
    }
}

#[test]
fn executed_subagent_bash_call_with_unresolvable_cd_stays_undetermined() {
    let (tmp, cwd) = fixture();
    let t = transcript(
        &tmp.path().canonicalize().unwrap(),
        &cwd,
        serde_json::json!({"type": "tool_result", "tool_use_id": "t1", "is_error": false,
            "content": "ok"}),
    );
    assert!(
        matches!(
            session_written_paths(t.to_str().unwrap()),
            Determination::Undetermined(_)
        ),
        "an executed write after an unresolvable cd must stay Undetermined (fail-closed)"
    );
}
