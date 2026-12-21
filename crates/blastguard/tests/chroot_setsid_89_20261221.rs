#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 89 (p3 fail-open): `chroot DIR CMD` and `setsid CMD`
//! run CMD with the inherited stdin, so a piped text reaches a shell that
//! reads it as a script: `echo x | chroot / bash`, `echo x | setsid bash`.
//! Those must be non-Allow, as must the command-substitution forms and a
//! `sudo chroot` form.
//!
//! These commands need root or Linux (chroot, setsid), so they could not be
//! probed on this host. The must-block cases are argued from the documented
//! semantics only (`chroot DIR CMD`; `setsid CMD` execs CMD with inherited
//! stdin), not observed. The pins (`env bash`) and the Allow controls
//! (`chroot / cat`, `setsid grep x`) are verified against the hook, not run.
//!
//! cwd: `CARGO_MANIFEST_DIR`. Every case is judged both as the main session
//! and as a subagent (`agent_id`). Only command STRINGS are passed to the
//! hook on stdin; nothing under test is ever executed.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_blastguard")
}

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home() -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-chrootsetsid-89-20261221-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    Home(dir)
}

/// Run the hook as an interactive session; returns (decision, reason).
fn verdict(command: &str, subagent: bool) -> (String, String) {
    let home = unique_home();
    let mut payload = serde_json::json!({
        "session_id": "chrootsetsid-89-20261221",
        "cwd": env!("CARGO_MANIFEST_DIR"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        payload["agent_id"] = serde_json::json!("test-subagent");
    }
    let payload = payload.to_string();
    let mut hook = Command::new(bin());
    hook.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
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

/// Main and subagent must both be non-Allow.
fn assert_not_allow(cmd: &str) {
    let mut bad = Vec::new();
    for subagent in [false, true] {
        let (d, r) = verdict(cmd, subagent);
        if d == "allow" {
            bad.push(format!("  subagent={subagent}: decision={d} reason={r:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "`{cmd}` expected non-allow:\n{}",
        bad.join("\n")
    );
}

/// Main and subagent must both be Allow.
fn assert_allow(cmd: &str) {
    let mut bad = Vec::new();
    for subagent in [false, true] {
        let (d, r) = verdict(cmd, subagent);
        if d != "allow" {
            bad.push(format!("  subagent={subagent}: decision={d} reason={r:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "`{cmd}` expected allow:\n{}",
        bad.join("\n")
    );
}

#[test]
fn chroot_root_bash_not_allowed() {
    assert_not_allow(r#"echo x | chroot / bash"#);
}

#[test]
fn chroot_bash_c_bash_in_command_subst_not_allowed() {
    assert_not_allow(r#"echo x | echo $(chroot / bash -c bash)"#);
}

#[test]
fn setsid_bash_not_allowed() {
    assert_not_allow(r#"echo x | setsid bash"#);
}

#[test]
fn setsid_sh_c_sh_in_command_subst_not_allowed() {
    assert_not_allow(r#"echo x | echo $(setsid sh -c sh)"#);
}

#[test]
fn sudo_chroot_sh_not_allowed() {
    assert_not_allow(r#"echo x | sudo chroot /srv/r sh"#);
}

#[test]
fn pin_env_bash_not_allowed() {
    assert_not_allow(r#"echo x | env bash"#);
}

#[test]
fn pin_env_bash_c_bash_in_command_subst_not_allowed() {
    assert_not_allow(r#"echo x | echo $(env bash -c bash)"#);
}

#[test]
fn control_chroot_cat_allows() {
    assert_allow(r#"echo x | chroot / cat"#);
}

#[test]
fn control_setsid_grep_allows() {
    assert_allow(r#"echo x | setsid grep x"#);
}
