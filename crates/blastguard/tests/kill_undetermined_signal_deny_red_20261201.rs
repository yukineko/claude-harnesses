#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-01, user ruling: Deny/Allow must be preserved by the kill
//! migration; `kill` aimed at pid -1 is system harm and must Deny).
//!
//! A comparison against the old binary found three commands that were Deny
//! and became Ask: the signal (or the `'-1` quoting) is statically
//! undetermined, but the pid operand is still literally `-1`.
//! Each call gets a private HOME and a fresh session id so the repeat ledger
//! cannot downgrade anything.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static N: AtomicU64 = AtomicU64::new(0);

fn verdict(command: &str) -> String {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let home = std::env::temp_dir().join(format!("bg-killsig-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    hook.env("HOME", &home)
        .env(
            "CLAUDE_CODE_SESSION_ID",
            format!("killsig-{}-{n}", std::process::id()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".to_string();
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"));
    doc.get("hookSpecificOutput")
        .and_then(|h| h.get("permissionDecision"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("no permissionDecision in {stdout}"))
}

fn check(forms: &[&str], want: &str) {
    let bad: Vec<String> = forms
        .iter()
        .filter_map(|f| {
            let got = verdict(f);
            (got != want).then(|| format!("{f}  => {got} (want {want})"))
        })
        .collect();
    assert!(bad.is_empty(), "wrong decision:\n{}", bad.join("\n"));
}

#[test]
fn undetermined_signal_with_literal_pid_minus_one_is_deny() {
    check(
        &[
            "kill $sig -1",
            "kill -$sig -1",
            "kill -9 '-1",
            "nohup kill $sig -1",
            "bash -c 'kill -$sig -1'",
        ],
        "deny",
    );
}

#[test]
fn control_undetermined_pid_stays_ask() {
    // Policy 2026-12-11 sec 0: a `$` pid operand is not a protected target
    // (kill is not a sec 2 class), so an undetermined pid is Allow.
    check(
        &[
            "kill $pid",
            "kill -9 $pid",
            "kill -9 -$pid",
            "kill -9 $(pgrep foo)",
        ],
        "allow",
    );
}

#[test]
fn undetermined_suffix_after_literal_minus_one_pid_is_deny() {
    // `-1$x` is `-1` when x is empty: the literal prefix names pid -1.
    check(&["kill -9 -1$x"], "deny");
}

#[test]
fn control_ordinary_kill_is_allow() {
    check(&["kill 1234"], "allow");
    // Policy 2026-12-11 sec 0: `$$` is no protected target; kill -0 only probes.
    check(&["kill -0 $$"], "allow");
}
