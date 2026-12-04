#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-01: moving `tee` to rules/tee.toml + ruleengine turned forms where `tee`
//! is merely an ARGUMENT of an unknown command word from Ask into Deny.
//! Baseline 62c06ff88 (measured): `echo tee`, `which tee`, `man tee`, `type tee`,
//! `mycmd tee`, `apropos tee`, `brew info tee`, ``echo `mod tee` `` are all ask.
//! Controls (must not change): real tee invocations stay deny, `grep tee f.txt` allow.
//! Each call gets a private HOME and a fresh session id, so the repeat ledger cannot
//! downgrade anything.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static N: AtomicU64 = AtomicU64::new(0);

fn run(command: &str) -> (String, String) {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let home = std::env::temp_dir().join(format!("bg-teearg-{}-{n}", std::process::id()));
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
            format!("teearg-{}-{n}", std::process::id()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".to_string(), stdout);
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"));
    let d = doc
        .get("hookSpecificOutput")
        .and_then(|h| h.get("permissionDecision"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("no permissionDecision in {stdout}"));
    // re-anchored: ruling 2026-12-04 Ask eradication (a marked deny is the detector's Ask)
    if stdout.contains("former Ask, denied for autonomous operation") {
        return ("ask".to_string(), stdout);
    }
    (d, stdout)
}

fn check(forms: &[&str], want: &str) {
    let bad: Vec<String> = forms
        .iter()
        .filter_map(|f| {
            let (got, out) = run(f);
            (got != want).then(|| format!("{f}  => {got} (want {want}): {out}"))
        })
        .collect();
    assert!(bad.is_empty(), "wrong decision:\n{}", bad.join("\n"));
}

#[test]
fn tee_as_argument_of_unknown_command_is_ask_not_deny() {
    check(
        &[
            "echo tee",
            "which tee",
            "man tee",
            "type tee",
            "mycmd tee",
            "apropos tee",
            "brew info tee",
        ],
        "ask",
    );
    // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
    // backtick command substitution is denied at the hook entrance (was: ask).
    check(&["echo `mod tee`"], "deny");
}

#[test]
fn control_real_tee_invocations_stay_deny() {
    check(
        &[
            "tee",
            "echo $(tee)",
            "x `tee;`",
            "echo x | tee /etc/hosts",
            "sudo tee /etc/hosts",
        ],
        "deny",
    );
}

#[test]
fn control_grep_tee_is_allow() {
    check(&["grep tee f.txt"], "allow");
}
