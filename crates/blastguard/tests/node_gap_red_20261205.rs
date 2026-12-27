#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05) for a user ruling.
//!
//! Ruling, verbatim: the user said 「nodeやadbも通して」 and chose
//! 「両方常に Allow」. Every `node` and `adb` invocation is Allow without judging
//! the content: script files, `-e`/`-p`, stdin, process substitution,
//! `adb shell ...`, `adb push/pull/install/logcat`. Two things stay Deny: system
//! harm visible in the command string, and any `$` in the command (the
//! 2026-12-04 ruling).
//!
//! Each test collects every failing case and prints each case's decision.
//!
//! This file covers two gaps in `node <(...)` handling: A (fail-open, node is
//! not the real consumer) and B (false positive, node given by path).
//!
//! DOES NOT PROVE: other interpreters or device tools, or `$`-bearing commands.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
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
        "node-adb-red-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decision(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "node-adb-red-20261205",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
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

/// Run the raw `command` in a committed git project holding `script.js` and
/// `a.txt`, return the decision.
fn project_decision(tag: &str, command: &str) -> (String, String) {
    let fx = fixture(tag);
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("script.js"), "console.log(1)\n").unwrap();
    std::fs::write(proj.join("a.txt"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    decision(&fx, &proj, command)
}

/// Every command must have decision `want`; prints each case's decision.
fn assert_all(label: &str, want: &str, commands: &[&str]) {
    let mut failures = Vec::new();
    for (i, c) in commands.iter().enumerate() {
        let (d, r) = project_decision(&format!("{label}-{i}"), c);
        println!("{label}[{i}] {c:?} => {d} ({r})");
        if d != want {
            failures.push(format!("{c:?} must be {want}, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Gap B (false positive): node by path / after a pipe is still node.

/// Every command must NOT be Allow (Ask or Deny); prints each case's decision.
fn assert_none_allow(label: &str, commands: &[&str]) {
    let mut failures = Vec::new();
    for (i, c) in commands.iter().enumerate() {
        let (d, r) = project_decision(&format!("{label}-{i}"), c);
        println!("{label}[{i}] {c:?} => {d} ({r})");
        if d == "allow" {
            failures.push(format!("{c:?} must not be allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Re-anchored to not-Allow: user ruling 2026-12-28 (pin -> not Allow); commit a3815e4a4 narrowed the
// procsub relaxation to the AST supported subset, and these three shapes are outside it (now Deny).
// The original 2026-12-05 ruling pinned Allow here.

#[test]
fn gap_b_absolute_path_node_procsub_is_not_allow() {
    assert_none_allow("gapb1", &["/usr/local/bin/node <(echo hi)"]);
}

#[test]
fn gap_b_dot_slash_node_procsub_is_not_allow() {
    assert_none_allow("gapb2", &["./node <(echo hi)"]);
}

#[test]
fn gap_b_pipe_then_absolute_node_procsub_is_not_allow() {
    assert_none_allow("gapb3", &["echo x | /usr/bin/node <(echo hi)"]);
}

#[test]
fn control_plain_node_procsub_is_allow() {
    assert_all("ctl", "allow", &["node <(echo hi)"]);
}
