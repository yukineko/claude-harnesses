#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! User rulings 2026-12-13: `git stash clear` is Allow (like `git stash drop`),
//! and the total `$` ban is discarded. System-harm targets stay refused through
//! other rules. Verdicts are read from the real hook binary (post mission filter).

use std::io::Write;
use std::process::{Command, Stdio};

/// `(permissionDecision, reason)`; an empty hook output is the Allow verdict.
fn verdict(command: &str) -> String {
    let dir = std::env::temp_dir().join("bg-stash-clear-controls-20261213");
    std::fs::create_dir_all(&dir).unwrap();
    let p = serde_json::json!({
        "session_id": "stash-clear-controls-20261213",
        "cwd": dir,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("BLASTGUARD_APPROVALS_DIR", dir.join("store"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(p.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    if stdout.trim().is_empty() {
        assert!(out.status.success(), "hook failed: {:?}", out);
        return "allow".to_string();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

#[test]
fn stash_clear_and_plain_dollar_commands_are_allow() {
    for cmd in [
        "git stash clear",
        "git stash drop",
        "echo $FOO",
        "ls $FOO",
        "cat $FOO/x.txt",
        "x=1; echo $x",
        "echo $(date)",
    ] {
        assert_eq!(verdict(cmd), "allow", "{cmd}");
    }
}

#[test]
fn system_harm_and_undetermined_dollar_write_target_stay_refused() {
    for cmd in ["rm -rf $HOME", "cp a $FOO/b"] {
        assert_ne!(verdict(cmd), "allow", "{cmd}");
    }
}
