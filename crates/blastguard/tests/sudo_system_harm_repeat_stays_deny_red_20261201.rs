#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-01, user ruling: system harm is never downgraded on repeat,
//! through any wrapper). `sudo <system-harm>` is Denied with the generic sudo
//! reason (PRIVILEGE_REASON, no SYSTEM_HARM_MARK), so `downgrade_on_repeat`
//! turns the 2nd/3rd identical request into Ask. Sudo-general Deny keeps
//! downgrading (control).

#[path = "support/bounded.rs"]
mod bounded;

use std::path::PathBuf;
use std::process::{Command, Stdio};

fn scratch_home(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bg-sudoharm-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn verdict(home: &PathBuf, session: &str, command: &str) -> String {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    hook.env("HOME", home)
        .env("CLAUDE_CODE_SESSION_ID", session)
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

fn assert_deny_three_times(tag: &str, command: &str) {
    let home = scratch_home(tag);
    let session = format!("sess-{tag}");
    for n in 1..=3 {
        assert_eq!(
            verdict(&home, &session, command),
            "deny",
            "request #{n} of `{command}`: system harm must stay Deny on repeat"
        );
    }
}

#[test]
fn sudo_kill_minus_one_stays_deny_on_repeat() {
    assert_deny_three_times("sudokill", "sudo kill -9 -1");
}

#[test]
fn sudo_tee_etc_hosts_stays_deny_on_repeat() {
    assert_deny_three_times("sudotee", "sudo tee /etc/hosts");
}

#[test]
fn sudo_rm_rf_root_stays_deny_on_repeat() {
    assert_deny_three_times("sudorm", "sudo rm -rf /");
}

/// CONTROLS — currently correct, must keep holding.
#[test]
fn control_unwrapped_and_other_wrappers_stay_deny() {
    assert_deny_three_times("ctl-kill", "kill -9 -1");
    assert_deny_three_times("ctl-env", "env kill -9 -1");
    assert_deny_three_times("ctl-bash", "bash -c 'kill -9 -1'");
    assert_deny_three_times("ctl-tee", "echo x | tee /etc/hosts");
}

/// CONTROL: sudo + harmless is a general Deny that may be downgraded on
/// repeat (design preserved). Measured 2026-12-01 on this tree.
#[test]
fn control_sudo_ls_stays_deny_on_repeat() {
    let home = scratch_home("sudols");
    assert_eq!(verdict(&home, "sess-sudols", "sudo ls"), "deny", "first");
    // Policy 2026-12-11 (section 2b): sudo is Deny whatever it runs and nothing is Ask, so the
    // repeat no longer downgrades.
    assert_eq!(
        verdict(&home, "sess-sudols", "sudo ls"),
        "deny",
        "sudo-general Deny must not downgrade on repeat"
    );
}
