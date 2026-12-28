#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! PINNING (2026-12-28), backlog b3596b03 (follow-up of c9dfa26f / 44a115aeb).
//!
//! `VerdictAcc` lets a later Ask that `mission::reason_is_kept(.., None, None)` keeps replace an
//! earlier Ask it does not. The worry: an earlier Ask kept only given the command (the
//! Main-principle `git-push-force` / `-delete` / `-plus-refspec` Asks, `keep_rule` in mission.rs)
//! replaced by a later Ask that the real filter drops via `given_up_for_proven_line`.
//! No RED was found: that drop needs `LineCtx::proven()`, whose shape (mission_line.rs
//! `proven_shape`) admits only cd/ls/pwd/echo/true/rm and git status|log|diff|show|branch|reset|
//! clean|checkout|restore|switch|worktree remove, and returns false for `git push`; a line with
//! the push Ask is therefore never proven. These cases pin the strongest candidates (both orders,
//! both modes): none may be Allow.
//!
//! DOES NOT PROVE: that no other reason pair exists, nor the opposite direction (an earlier
//! droppable Ask hiding a later command-conditional push Ask): the candidates with a droppable
//! Ask first all contain the adb unknown-option Ask, which is itself kept, so they do not
//! exercise that direction. That direction is UNVERIFIED.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "vacc-b3596b03-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn decision(command: &str, subagent: bool) -> (String, String) {
    let fx = fixture(if subagent { "sub" } else { "main" });
    let cwd = fx.base.join("src").join("proj");
    let mut p = serde_json::json!({
        "session_id": "vacc-b3596b03-20261228",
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

/// Every command must have decision `want` in BOTH modes; each case printed.
fn assert_all(want: &str, commands: &[String]) {
    let mut failures = Vec::new();
    for c in commands {
        for subagent in [false, true] {
            let (d, r) = decision(c, subagent);
            println!("{c:?} subagent={subagent} => {d} ({r})");
            if d != want {
                failures.push(format!("{c:?} subagent={subagent}: want {want}, got {d}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn candidates() -> Vec<String> {
    let push = "git push --force origin main";
    let drop_ask = r"adb -x $'\x70ull' /s /etc/hosts";
    vec![
        format!("{push} && {drop_ask}"),
        format!("{push}; {drop_ask}"),
        format!("{push} && git -C . reset --hard"),
        format!("{drop_ask} && {push}"),
        format!("{drop_ask}; {push}"),
        format!("{drop_ask} | {push}"),
        format!("bash -c \"{drop_ask}; {push}\""),
        format!("echo $(true) && {push}"),
        "git push -f origin main".to_string(),
        "git push --delete origin main".to_string(),
        "git push origin +main".to_string(),
    ]
}

#[test]
fn kept_ask_replacement_never_turns_a_block_into_allow() {
    let mut failures = Vec::new();
    for c in candidates() {
        for subagent in [false, true] {
            let (d, r) = decision(&c, subagent);
            println!("{c:?} subagent={subagent} => {d} ({r})");
            if d == "allow" {
                failures.push(format!("{c:?} subagent={subagent}: got allow"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
