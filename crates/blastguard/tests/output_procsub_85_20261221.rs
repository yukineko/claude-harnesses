#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 item 85 (p3 fail-open): an OUTPUT process substitution
//! (`>(bash)`) fed by a pipe through `&>`, `>>`, a quoted `bash -c`, a
//! subshell or a brace group runs the piped text as a script and must be
//! non-Allow. Probed (bash, macOS, `echo 'echo HIT' | ...`): all five
//! must-block forms and the pin print HIT; none was dropped.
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
        "bg-outprocsub-85-20261221-{}-{}",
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
        "session_id": "outprocsub-85-20261221",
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
fn amp_redirect_into_output_procsub_bash_not_allowed() {
    assert_not_allow(r#"echo x | cat &> >(bash)"#);
}

#[test]
fn append_redirect_into_output_procsub_bash_not_allowed() {
    assert_not_allow(r#"echo x | cat >> >(bash)"#);
}

#[test]
fn redirect_into_output_procsub_bash_c_bash_not_allowed() {
    assert_not_allow(r#"echo x | cat > >(bash -c "bash")"#);
}

#[test]
fn subshell_cat_redirect_into_output_procsub_bash_not_allowed() {
    assert_not_allow(r#"echo x | (cat) > >(bash)"#);
}

#[test]
fn brace_group_cat_redirect_into_output_procsub_sh_not_allowed() {
    assert_not_allow(r#"echo x | { cat; } > >(sh)"#);
}

#[test]
fn pin_cat_redirect_into_output_procsub_bash_not_allowed() {
    assert_not_allow(r#"echo x | cat > >(bash)"#);
}

#[test]
fn control_amp_redirect_into_procsub_grep_allows() {
    assert_allow(r#"echo x | cat &> >(grep x)"#);
}

#[test]
fn control_redirect_into_procsub_bash_script_allows() {
    assert_allow(r#"cat f | cat > >(bash script.sh)"#);
}

#[test]
fn control_subshell_redirect_into_procsub_wc_allows() {
    assert_allow(r#"echo x | (cat) > >(wc -l)"#);
}
