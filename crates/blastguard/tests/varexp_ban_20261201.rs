#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! blastguard hook must Deny commands holding forbidden variable expansion /
//! substitution (user ruling 2026-12-01; `harness_core::shellexp`), while an
//! allowed `"$HOME"` use is not denied.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(command: &str) -> (String, String) {
    let home = tempfile::tempdir().unwrap();
    let h = home.path().canonicalize().unwrap();
    let payload = serde_json::json!({
        "session_id": "varexp-ban-20261201",
        "cwd": h,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env_clear()
        .env("HOME", &h)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .current_dir(&h)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("blastguard spawns");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let o = &v["hookSpecificOutput"];
    (
        o["permissionDecision"].as_str().unwrap_or("?").to_string(),
        o["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn assert_denied(cmd: &str) {
    let (d, r) = run(cmd);
    assert_eq!(d, "deny", "{cmd:?} reason={r:?}");
    assert!(
        r.contains("shellexp") || r.contains("variable expansion"),
        "reason must mention shellexp / variable expansion: {r:?}"
    );
}

#[test]
fn own_variable_is_denied() {
    assert_denied("W=/tmp; cd $W && ls");
}

#[test]
fn command_substitution_is_denied() {
    assert_denied("ls $(pwd)");
}

#[test]
fn home_expansion_is_not_denied() {
    // re-anchored: ruling 2026-12-04 any $ → Deny (was assert_ne deny).
    let (d, r) = run("ls \"$HOME\"");
    assert_eq!(d, "deny", "reason={r:?}");
}
