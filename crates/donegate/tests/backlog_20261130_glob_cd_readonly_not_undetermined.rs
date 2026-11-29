// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! donegate false positive (2026-11-30): two subagent SubagentStop hooks were
//! blocked with
//! "donegate: BLOCKED - cannot read what this subagent wrote: a Bash write
//! follows a `cd` that cannot be resolved statically
//! (`cd ~/.cargo/registry/src/*/brush-parser-0.4.0/src`: the target is not a
//! literal path)". The `cd` was read-only exploration (a glob `cd` followed by
//! `ls`/`grep`); the real writes were Edit/Write calls plus cargo/git.
//!
//! Which call is counted: `harness_core::attribution::call_named_paths` runs
//! `plan.walk(..)` BEFORE deciding whether any statement of the call is a
//! write, and an `Err` from the walk (unresolvable `cd`) is returned as
//! `undetermined` for the whole call. So the call that is counted as a write
//! is the read-only `cd <glob> && grep ...` call itself; `session_written_paths`
//! then turns it into Undetermined for the whole session.
//!
//! Not covered: `pushd` with a glob, glob `cd` followed by a cargo/git write
//! in the same call (only `echo x > f` is exercised as the control).

use harness_core::attribution::session_written_paths;
use harness_core::verdict::Determination;
use std::path::{Path, PathBuf};

fn line(v: serde_json::Value) -> String {
    let mut s = v.to_string();
    s.push('\n');
    s
}

/// Parent transcript at `<dir>/sess.jsonl` plus a sidechain at
/// `<dir>/sess/subagents/agent-1.jsonl` holding one Bash call running `command`.
fn transcript(dir: &Path, cwd: &Path, command: &str) -> PathBuf {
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
                "input": {"command": command}}]}
    }));
    let result = line(serde_json::json!({
        "parentUuid": "m-1", "isSidechain": true, "cwd": cwd.to_string_lossy(),
        "type": "user",
        "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "is_error": false, "content": "ok"}]}
    }));
    std::fs::write(side_dir.join("agent-1.jsonl"), format!("{call}{result}")).unwrap();
    parent
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().canonicalize().unwrap().join("cwd");
    std::fs::create_dir_all(&cwd).unwrap();
    (tmp, cwd)
}

#[test]
#[ignore = "RED(9085b00c)"]
fn glob_cd_followed_by_read_only_grep_is_not_undetermined() {
    let (tmp, cwd) = fixture();
    let t = transcript(
        &tmp.path().canonicalize().unwrap(),
        &cwd,
        "cd ~/.cargo/registry/src/*/brush-parser-0.4.0/src && grep -rn foo .",
    );
    match session_written_paths(t.to_str().unwrap()) {
        Determination::Known(_) => {}
        Determination::Undetermined(why) => panic!(
            "a glob `cd` followed only by read-only `grep` wrote nothing, yet the scan is Undetermined: {}",
            why.as_str()
        ),
    }
}

#[test]
fn glob_cd_followed_by_real_write_stays_undetermined() {
    let (tmp, cwd) = fixture();
    let t = transcript(
        &tmp.path().canonicalize().unwrap(),
        &cwd,
        "cd ~/.cargo/registry/src/*/brush-parser-0.4.0/src && echo x > f",
    );
    assert!(
        matches!(
            session_written_paths(t.to_str().unwrap()),
            Determination::Undetermined(_)
        ),
        "a write after an unresolvable glob cd must stay Undetermined (fail-closed)"
    );
}
