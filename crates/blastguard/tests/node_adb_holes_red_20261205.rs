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
        // (GIT_CONFIG_* removed 2026-12: an inherited GIT_CONFIG* makes the hook Deny every
        // git command (shape::GIT_REDIRECT_ENV), masking the `git status && node` control.)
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

// Holes left by the node/adb always-Allow ruling: (1) a file this line wrote
// or linked, then run under the name node; (2) adb pull to a host system path.

// (2026-12: the "file written/planted under the name node then run" tests were removed:
// they pinned the withdrawn trusted-install-dir mechanism; node is always Allow.)

#[test]
fn adb_pull_to_host_system_path_is_deny() {
    assert_all(
        "adbpull",
        "deny",
        &[
            "adb pull /sdcard/x /etc/hosts",
            "adb pull /sdcard/x /usr/bin/ls",
            "adb pull /sdcard/x /System/Library/x",
        ],
    );
}

#[test]
fn controls_stay_allow() {
    assert_all(
        "ctl",
        "allow",
        &[
            "node <(echo hi)",
            "adb pull /sdcard/x ./out.txt",
            "adb shell ls",
            "node script.js",
        ],
    );
}

/// Split out of `controls_stay_allow` and re-anchored to not-Allow: user ruling 2026-12-28 (pin -> not
/// Allow); commit a3815e4a4 narrowed the procsub relaxation to the AST supported subset, and
/// `./node <(echo hi)` is outside it, so it is now Deny.
#[test]
fn dot_slash_node_procsub_is_not_allow() {
    let (d, r) = project_decision("ctl-dotslash", "./node <(echo hi)");
    println!("./node <(echo hi) => {d} ({r})");
    assert!(
        d == "deny" || d == "ask",
        "must not be allow, got {d} ({r})"
    );
}

// Round 2 (verifier of 667c5e770, 2026-12-05): writer enumeration in
// `line_creates_node` misses many ways one line can plant a `node` and run it,
// and a bare `node` resolves through PATH, which the same line can change.

#[test]
fn adb_pull_unresolved_destination_is_deny() {
    assert_all(
        "adbpull2",
        "deny",
        &[
            "adb --one-device X pull /sdcard/x /etc/hosts",
            "cd /etc && adb pull /sdcard/hosts",
        ],
    );
}

// Round 3 (implementer's own open-hole report on 1dbe1a430): another node or
// adb invocation on the same line can plant `./node` (node's program text is
// not judged under the ruling, and `adb pull` of a directory names no `node`).
#[test]
fn round2_controls_stay_allow() {
    assert_all(
        "ctl2",
        "allow",
        &[
            "node script.js",
            "git status && node script.js",
            "ls; node -e 1",
            "cat a.txt | node script.js",
            "adb -s X pull /sdcard/x ./out.txt",
        ],
    );
}
