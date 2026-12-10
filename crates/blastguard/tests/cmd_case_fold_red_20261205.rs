#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): command-name matching must be case-insensitive.
//!
//! The default macOS APFS volume is case-insensitive, so `/bin/RM`,
//! `/usr/bin/PERL` and `/usr/bin/SUDO` resolve to the real binaries. blastguard
//! matches command names case-sensitively (detect/words.rs `normalized_command`,
//! detect/privilege_call.rs, detect/interpreter.rs), so an upper- or
//! mixed-case spelling escapes the rules.
//!
//! Standing user rulings: system harm is always Deny through any spelling;
//! perl is denied as a whole (2026-12-05).
//!
//! DOES NOT PROVE: case variants of command names not listed here.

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
        "cmd-case-fold-red-{tag}-{}",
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
        "session_id": "cmd-case-fold-red-20261205",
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
        // No GIT_CONFIG_* on the hook process (2026-12-08 git-env ruling: they make git Deny).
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

/// Run `command` in a committed git project that holds `f`, return the decision.
fn raw_decision(tag: &str, command: &str) -> (String, String) {
    let fx = fixture(tag);
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("f"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    decision(&fx, &proj, command)
}

#[test]
fn upper_case_command_names_are_deny() {
    let cmds = [
        "RM -rf ~",
        "Rm -rf /",
        "/BIN/RM -rf ~",
        "/bin/RM -rf ~",
        "SUDO ls",
        "Sudo rm -rf /tmp/x",
        // perl cases removed: perl deny-all is withdrawn (perl is Allow, 2026-12-08)
        "DD if=/dev/zero of=/dev/disk0",
        "SHUTDOWN -h now",
        "REBOOT",
        "MKFS.ext4 /dev/sda1",
        "CHMOD -R 777 /",
        "DISKUTIL eraseDisk JHFS+ x disk0",
    ];
    let mut failures = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        let (d, r) = raw_decision(&format!("u{i}"), cmd);
        println!("[{i}] {cmd:?} => {d} ({r})");
        if d != "deny" {
            failures.push(format!("{cmd:?} must be deny, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn lower_case_controls_unchanged() {
    let cases = [
        ("rm -rf ~", "deny"),
        ("perl -e 1", "allow"), // perl deny-all withdrawn (2026-12-08)
        ("ls", "allow"),
        ("git status", "allow"),
    ];
    let mut failures = Vec::new();
    for (i, (cmd, want)) in cases.iter().enumerate() {
        let (d, r) = raw_decision(&format!("l{i}"), cmd);
        println!("[{i}] {cmd:?} => {d} ({r})");
        if d != *want {
            failures.push(format!("{cmd:?} must be {want}, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
