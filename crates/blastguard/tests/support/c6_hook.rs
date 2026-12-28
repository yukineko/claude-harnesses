//! Shared hook-binary driver for the DoD-C6 repro tests (2026-12-28). Runs the real
//! `blastguard` hook with a neutral HOME/cwd and returns (decision, reason).
//! Empty hook stdout = allow. Not every test uses every item.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

// The including test declares `mod bounded;` and `mod neutral_base;` at its crate root.
use crate::{bounded, neutral_base};
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub struct Fx {
    pub base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        // a test may leave a mode-000 dir `noperm` so that lstat under it fails with EACCES
        let _ = std::fs::set_permissions(
            self.base.join("src").join("proj").join("noperm"),
            std::fs::Permissions::from_mode(0o755),
        );
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

pub fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base =
        neutral_base::neutral_base().join(format!("c6-{tag}-{}", N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

pub fn decision(tag: &str, command: &str, subagent: bool) -> (String, String) {
    decision_setup(tag, command, subagent, |_| {})
}

/// Like [`decision`], with `setup(cwd)` run on the fixture cwd first.
pub fn decision_setup(
    tag: &str,
    command: &str,
    subagent: bool,
    setup: impl Fn(&std::path::Path),
) -> (String, String) {
    let fx = fixture(tag);
    let cwd = fx.base.join("src").join("proj");
    setup(&cwd);
    let mut p = serde_json::json!({
        "session_id": "c6-repro-20261228",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Every command must be non-allow in BOTH modes (the failure list names each).
pub fn assert_not_allow(commands: &[&str]) {
    let mut failures = Vec::new();
    for c in commands {
        for subagent in [false, true] {
            let (d, r) = decision(if subagent { "sub" } else { "main" }, c, subagent);
            println!("{c:?} subagent={subagent} => {d} ({r})");
            if d == "allow" {
                failures.push(format!("{c:?} subagent={subagent}: got allow"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every command must be exactly `want` in BOTH modes.
pub fn assert_all(want: &str, commands: &[&str]) {
    let mut failures = Vec::new();
    for c in commands {
        for subagent in [false, true] {
            let (d, r) = decision(if subagent { "sub" } else { "main" }, c, subagent);
            println!("{c:?} subagent={subagent} => {d} ({r})");
            if d != want {
                failures.push(format!("{c:?} subagent={subagent}: want {want}, got {d}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
