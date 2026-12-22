#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/gate-block-to-issue.md C1: a PreToolUse deny / ask reason of the
//! hook binary ends with the "file it as an issue and go on" sentence.
//!
//! DOES NOT PROVE: every deny rule (all go through one serialiser today, but
//! only the listed routes are observed), nor the panic path (exit 2, stderr).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::PathBuf;
use std::process::{Command, Stdio};

const HINT: &str = "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。";

struct Fx {
    base: PathBuf,
    proj: PathBuf,
}

fn fixture(tag: &str) -> Fx {
    let base = neutral_base::neutral_base().join(format!("deny-issue-hint-{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let proj = base.join("src").join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    let o = Command::new("git")
        .args(["init", "-b", "main"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .current_dir(&proj)
        .output()
        .expect("git runs");
    assert!(o.status.success());
    Fx { base, proj }
}

/// (decision, reason); no output = ("allow", "").
fn hook(fx: &Fx, stdin: &str) -> (String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &fx.proj)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(&fx.proj)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, stdin.as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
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

fn bash(fx: &Fx, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "deny-issue-hint-20261222",
        "cwd": fx.proj,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    hook(fx, &p.to_string())
}

fn assert_hint((d, r): (String, String)) {
    println!("{d}: {r}");
    assert!(d == "deny" || d == "ask", "fixture: must block, got {d}");
    assert!(r.trim_end().ends_with(HINT), "reason lacks the hint: {r}");
}

/// The decision and the original reason survive (holds with or without HINT).
fn assert_kept((d, r): (String, String)) {
    println!("{d}: {r}");
    assert_eq!(d, "deny", "reason={r}");
    let original = r.trim_end().trim_end_matches(HINT).trim();
    assert!(!original.is_empty(), "the original reason is gone: {r}");
}

const NORMAL: &str = "rm -rf /";
const MAIN_PUSH: &str = "git push --force origin main";
const UNPARSEABLE: &str = "this is not json {";

#[test]
fn hint_on_normal_deny() {
    assert_hint(bash(&fixture("normal"), NORMAL));
}

#[test]
fn hint_on_main_force_push_deny() {
    assert_hint(bash(&fixture("main-push"), MAIN_PUSH));
}

#[test]
fn hint_on_undetermined_payload_deny() {
    assert_hint(hook(&fixture("undetermined"), UNPARSEABLE));
}

#[test]
fn guard_normal_deny_keeps_decision_and_reason() {
    assert_kept(bash(&fixture("guard-normal"), NORMAL));
}

#[test]
fn guard_main_force_push_keeps_decision_and_reason() {
    assert_kept(bash(&fixture("guard-main-push"), MAIN_PUSH));
}

#[test]
fn guard_undetermined_keeps_decision_and_reason() {
    assert_kept(hook(&fixture("guard-undetermined"), UNPARSEABLE));
}

#[test]
fn guard_allow_has_no_hint() {
    let (d, r) = bash(&fixture("allow"), "ls");
    assert_eq!(d, "allow", "reason={r}");
    assert!(!r.contains("backlog add --untestable"), "{r}");
}
