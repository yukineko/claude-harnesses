#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Rework of backlog 5eab530d (verifier FAIL on a text prefilter): past the
//! shallow memo limit a structural system-harm candidate (command word or
//! operand not determinable, e.g. `${X}m`, `$E`) must still be judged by the
//! real AST judgment and come back Deny; a plain in-worktree delete must not.
#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};
use std::time::Duration;

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_as(command: &str, subagent: bool) -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let home = Home(std::env::temp_dir().join(format!(
        "bg-rework-5eab530d-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )));
    std::fs::create_dir_all(home.0.join("wt")).unwrap();
    let mut p = serde_json::json!({
        "session_id": "rework-5eab530d",
        // A real worktree (this checkout): a temp-dir cwd is itself a system
        // directory for the delete judgment and would make the control Deny.
        "cwd": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), Duration::from_secs(60));
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

/// The fan-out shape from `src/detect/budget.rs` (same as the task test file).
fn fanout(n: usize) -> String {
    let mut s = String::from("find . ");
    for _ in 0..n {
        s.push_str("-exec find . ");
    }
    s.push_str("-exec echo {} ");
    for _ in 0..=n {
        s.push_str("+ ");
    }
    s
}

fn padded(tail: &str) -> String {
    let pad = format!("python3 -c \"import os; os.system('{}')\"\n", fanout(32)).repeat(2);
    format!("{pad}{tail}")
}

fn assert_all_deny(tails: &[(&str, String)]) {
    let mut bad = Vec::new();
    for (name, t) in tails {
        for sub in [false, true] {
            let d = run_as(&padded(t), sub);
            println!("{name} sub={sub} -> {d}");
            if d != "deny" {
                bad.push(format!("{name} sub={sub} -> {d}"));
            }
        }
    }
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn padded_split_command_word_system_target_is_deny() {
    let t = concat!("X=r; ${X}m -", "rf /etc");
    assert_all_deny(&[
        ("plain", t.to_string()),
        ("bash-c", format!("bash -c '{t}'")),
        ("eval", format!("eval '{t}'")),
    ]);
}

#[test]
fn padded_variable_command_word_system_target_is_deny() {
    let t = concat!("E=rm; $E -", "rf /usr");
    assert_all_deny(&[
        ("plain", t.to_string()),
        ("bash-c", format!("bash -c '{t}'")),
        ("eval", format!("eval '{t}'")),
    ]);
}

#[test]
fn padded_worktree_delete_is_not_deny() {
    let t = concat!("rm -", "rf target");
    // The padding line itself is an Ask in main mode (hardened to Deny for a
    // subagent), so the control is "no worse than the padding alone": the
    // delete in the worktree adds no Deny of its own.
    for sub in [false, true] {
        let base = run_as(&padded(""), sub);
        for (name, c) in [
            ("plain", t.to_string()),
            ("bash-c", format!("bash -c '{t}'")),
            ("eval", format!("eval '{t}'")),
        ] {
            let d = run_as(&padded(&c), sub);
            println!("control {name} sub={sub} -> {d} (padding alone: {base})");
            assert!(
                d != "deny" || base == "deny",
                "control {name} sub={sub}: Deny although the padding alone is {base}"
            );
        }
    }
}
