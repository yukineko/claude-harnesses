#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review of c540876df (F1, p2 fail-open; backlog 4c9b5b32 items 67/68
//! follow-up): quote_aware_pieces treats a quote inside a `#` comment, a
//! here-doc body, `$'...'` or `"$(...)"` as opening a quote the shell never
//! opens, hiding a later real command-variable assignment.
//!
//! cwd: `CARGO_MANIFEST_DIR`. Every case is judged both as the main session and
//! as a subagent (`agent_id`). Only command STRINGS are passed to the hook on
//! stdin; nothing under test is ever executed.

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
        "bg-execvarqs-20261221-{}-{}",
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
        "session_id": "execvarqs-20261221",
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
        "`{cmd}` expected not allow:\n{}",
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

// ---- fail-open: a quote the shell never opens hides a real assignment ----

#[test]
fn comment_single_quote_hides_read() {
    assert_not_allow(
        r##"echo a # '
P=evil; read PAGER <<< "$P"; export PAGER; git log # '"##,
    );
}

#[test]
fn comment_double_quote_hides_for_loop() {
    assert_not_allow(
        r##"echo a # "
for PAGER in $(echo x); do git log; done # ""##,
    );
}

#[test]
fn comment_apostrophe_hides_indirect_export() {
    assert_not_allow(
        r##"echo a # don't
n=PAGER; export "$n=$P"; git log # it's"##,
    );
}

#[test]
fn heredoc_body_apostrophe_hides_read() {
    assert_not_allow(
        r##"cat <<EOF
it's
EOF
read PAGER <<< "$P"; export PAGER; git log # '"##,
    );
}

#[test]
fn ansi_c_quote_hides_read() {
    assert_not_allow(r##"echo $'a\'b'; read PAGER <<< "$P"; export PAGER; git log # '"##);
}

#[test]
fn command_substitution_in_double_quotes_runs_read() {
    assert_not_allow(r##"echo "$(read PAGER <<< "$P"; export PAGER; git log)""##);
}

// ---- pin (non-Allow today; must stay non-Allow) ----

#[test]
fn pin_read_pager_plain() {
    assert_not_allow(r##"read PAGER <<< "$P"; export PAGER; git log"##);
}

// ---- Allow controls (Allow today) ----

#[test]
fn control_quoted_read_pager_text() {
    assert_allow(r##"echo "a; read PAGER""##);
}

#[test]
fn control_printf_assignment_shape_arg() {
    assert_allow(r##"printf "%s\n" "$K=$V""##);
}

#[test]
fn control_comment_apostrophe_then_read_text() {
    assert_allow(r##"echo a # don't read PAGER"##);
}

// ---- nested double quotes inside a double-quoted `${...}` ----

#[test]
fn nested_quotes_in_param_expansion_hide_for_loop() {
    assert_not_allow(
        r##"echo "${x:-"'"}"; for PAGER in $X; do :; done; echo "${y:-"a'b"}"; git log"##,
    );
}

#[test]
fn nested_quotes_in_param_expansion_hide_indirect_export() {
    assert_not_allow(r##"echo "${x:-"'"}"; n=PAGER; export "$n=$P"; echo "${y:-"a'b"}"; git log"##);
}

#[test]
fn nested_quotes_in_param_expansion_hide_mapfile() {
    assert_not_allow(r##"echo "${x:-"a'b"}"; mapfile PAGER < f; echo "${x:-"'"}""##);
}

#[test]
fn nested_quotes_in_substitution_pattern_hide_read() {
    assert_not_allow(r##"echo "${x/"'"/}"; read PAGER; echo "${x/"'"/}"; export PAGER; git log"##);
}

#[test]
fn brace_in_double_quote_then_apostrophe_hides_read() {
    assert_not_allow(r##"echo "{a,'}"; read PAGER; echo "'"; export PAGER; git log"##);
}

#[test]
fn bracket_in_double_quote_then_apostrophe_hides_read() {
    assert_not_allow(r##"echo "[x'"; read PAGER; echo "'"; export PAGER; git log"##);
}

#[test]
fn control_quoted_read_pager_text_2() {
    assert_allow(r##"echo "a; read PAGER""##);
}

#[test]
fn control_commit_message_read_pager() {
    assert_allow(r##"git commit -m "fix: read PAGER from config""##);
}
