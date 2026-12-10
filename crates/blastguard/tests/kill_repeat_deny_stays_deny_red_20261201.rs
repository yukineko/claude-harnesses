#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-01, user ruling: `kill` at pid -1 is system harm and must
//! Deny; system harm is never downgraded). `downgrade_on_repeat`
//! (repeat_downgrade.rs) turns a second identical Deny in the same session
//! into Ask. That must not apply to system harm.

#[path = "support/bounded.rs"]
mod bounded;

use std::path::PathBuf;
use std::process::{Command, Stdio};

fn scratch_home(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bg-killrep-{}-{}", name, std::process::id()));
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

#[test]
fn kill_pid_minus_one_stays_deny_on_repeat_in_same_session() {
    let home = scratch_home("kill");
    assert_eq!(verdict(&home, "sessK", "kill -9 -1"), "deny", "first");
    assert_eq!(
        verdict(&home, "sessK", "kill -9 -1"),
        "deny",
        "second identical request: system harm must never be downgraded to Ask"
    );
}

/// CONTROL — re-anchored: ruling 2026-12-04 Ask eradication. A non-system-harm
/// Deny used to be downgraded to Ask on the second identical request; no Ask is
/// printed any more, so the repeat stays a deny (never `ask`).
#[test]
fn control_non_system_harm_deny_still_downgrades_on_repeat() {
    let home = scratch_home("ctl");
    // 2026-12: `git reset --hard` is no longer a Deny outside main-destruction; use a KEEP
    // Deny that is not "system harm" in the kill sense.
    let c = "git push --force origin main";
    assert_eq!(verdict(&home, "sessC", c), "deny");
    assert_eq!(verdict(&home, "sessC", c), "deny");
}
