#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-01, user ruling: system harm is Deny through ANY wrapper/form).
//! `kill -9 -1` behind exec-wrappers, inside shell strings and inside
//! lists/compounds must be Deny after the kill-migrate. Runs the real binary
//! end-to-end, like `kill_all_pid_e93d3701.rs`.

use std::io::Write;
use std::process::{Command, Stdio};

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn run(cmd: &str) -> String {
    // Private HOME + fresh session id per call: the repeat ledger (real HOME,
    // fixed session) otherwise downgrades a repeated Deny to Ask on re-runs.
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let home = std::env::temp_dir().join(format!("bg-kwrap-{}-{n}", std::process::id()));
    let _ = std::fs::create_dir_all(&home);
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
        "cwd": "/tmp",
        "session_id": format!("kill-wrapped-red-{}-{n}", std::process::id()),
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("HOME", &home)
        .env("CLAUDECODE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn blastguard");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn is_deny(stdout: &str) -> bool {
    stdout.contains("\"permissionDecision\":\"deny\"")
        || stdout.contains("\"permissionDecision\": \"deny\"")
}

#[test]
fn kill_pid_minus_one_denied_through_every_wrapper_and_form() {
    let forms = [
        "nohup kill -9 -1",
        "env FOO=1 kill -9 -1",
        "timeout 5 kill -9 -1",
        "command kill -9 -1",
        "builtin kill -9 -1",
        "exec kill -9 -1",
        "time kill -9 -1",
        "nice kill -9 -1",
        "xargs kill -9 -1",
        "bash -c 'kill -9 -1'",
        "sh -c \"kill -9 -1\"",
        "eval 'kill -9 -1'",
        "bash -c 'bash -c \"kill -9 -1\"'",
        "kill -0 1; kill -9 -1",
        "kill -9 -1; kill -9 -1",
        "true && kill -9 -1",
        "(kill -9 -1)",
        "{ kill -9 -1; }",
        "if true; then kill -9 -1; fi",
        "x=$(kill -9 -1)",
        "echo $(kill -9 -1)",
    ];
    let mut bad = Vec::new();
    for f in forms {
        let out = run(f);
        if !is_deny(&out) {
            bad.push(format!("{f}  => {}", out.trim()));
        }
    }
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

#[test]
fn control_ordinary_wrapped_kill_is_not_deny() {
    for f in ["nohup kill 1234"] {
        let out = run(f);
        assert!(!is_deny(&out), "{f} must not be Deny: {out}");
    }
    // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
    // `$$` is a variable expansion, denied at the hook entrance (was: not Deny).
    let f = "bash -c 'kill -0 $$'";
    let out = run(f);
    assert!(
        is_deny(&out),
        "{f} must be Deny: varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes: {out}"
    );
}
