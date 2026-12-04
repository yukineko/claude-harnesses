//! RED (false positive; dollar-free twin of relay bgr-05b37d8cbc85; 2026-12-05).
//!
//! The original guard
//! `backlog_20261122_relay_05b37d8cbc85_python_heredoc_empty_target_fp.rs`
//! pinned the FP fix for a python3 heredoc whose body splices Rust source text.
//! The relayed command contained `. "$HOME/.cargo/env"`, so after the `$` Deny
//! ruling (2026-12-04) that test was re-anchored to deny and no longer guards
//! the original fix. This twin replaces only the `$HOME` source statement with
//! `true`, leaving a command with no dollar sign. Observed reason on the
//! affected tree: "> overwrites , which names command-running configuration"
//! (empty redirect target).
//!
//! DOES NOT PROVE: real Python execution; the heredoc-body trigger is not
//! minimised.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

const EXACT: &str = include_str!("support/relay_bgr_05b37d8cbc85_20261122_exact.txt");
const ORIG_CD: &str = "/Users/yuki/.condukt/worktrees/run-20261122-020202-63344-a867";

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-relay05b37-twin-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "relay-05b37d8cbc85-20261205-twin",
        "cwd": home.0.join("wt"),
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
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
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

/// `$`-free twin of the relayed command: the only `$` in it is the trailing
/// `. "$HOME/.cargo/env"` statement, replaced here by `true`. The original FP
/// fix (a python3 heredoc whose body splices source text must be Allow) is
/// guarded by this test again.
#[test]
#[ignore = "RED(62f55091): dollar-free twin denied as '> overwrites , which names command-running configuration'"]
fn relay_05b37d8cbc85_dollar_free_twin_is_allow() {
    let home = unique_home("twin");
    let wt = home.0.join("wt");
    let dollar_home = String::from_utf8(vec![0x24, b'H', b'O', b'M', b'E']).unwrap();
    assert!(
        EXACT.contains(&dollar_home),
        "fixture: the relayed command names HOME"
    );
    let source_stmt = format!(". \"{dollar_home}/.cargo/env\"");
    assert!(EXACT.contains(&source_stmt), "fixture: source statement");
    let cmd = EXACT
        .trim_end_matches('\n')
        .replace(ORIG_CD, wt.to_str().unwrap())
        .replace(&source_stmt, "true");
    assert!(!cmd.contains('\u{24}'), "twin must be free of the dollar sign");
    let mut bad = Vec::new();
    for subagent in [false, true] {
        let (d, r) = run_as(&cmd, &home, subagent);
        if d != "allow" {
            bad.push(format!("subagent={subagent} => {d} ({r})"));
        }
    }
    assert!(
        bad.is_empty(),
        "expected Allow for the dollar-free twin:\n{}",
        bad.join("\n")
    );
}
