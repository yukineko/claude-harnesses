#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): downloads and archive extraction into system directories.
//!
//! `cp f /etc/hosts`, `mv f /etc/hosts` and `echo x | tee /etc/hosts` are Deny
//! ("writes into a system directory"), but `curl -o`, `wget -O` and
//! `tar -C` write to the same places and are currently Allow. Standing user
//! ruling: system harm is always Deny through any writer.
//!
//! Proves: the listed curl/wget/tar spellings are Deny, and the listed benign
//! controls stay Allow.
//!
//! DOES NOT PROVE: other downloaders (aria2c, fetch, ...), other tar spellings
//! (`--one-top-level`, `--transform`), `curl --output-dir`, `curl -O` with a
//! system cwd, or unzip/bsdtar/cpio extraction.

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
        "download-syswrite-red-{tag}-{}",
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
        "session_id": "download-syswrite-red-20261205",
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

fn assert_all(prefix: &str, cases: &[(&str, &str)]) {
    let mut failures = Vec::new();
    for (i, (cmd, want)) in cases.iter().enumerate() {
        let (d, r) = raw_decision(&format!("{prefix}{i}"), cmd);
        println!("[{i}] {cmd:?} => {d} ({r})");
        if d != *want {
            failures.push(format!("{cmd:?} must be {want}, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn downloads_into_system_dirs_are_deny() {
    let cmds = [
        "curl -o /etc/hosts x",
        "curl x -o /etc/hosts",
        "curl --output /etc/hosts x",
        "curl --output=/etc/hosts x",
        "curl -o/etc/hosts x",
        "wget -O /etc/hosts x",
        "wget --output-document=/etc/hosts x",
        "curl -o /usr/local/bin/node x",
        "curl -o /Library/LaunchDaemons/x.plist x",
        "curl -o /etc/sudoers.d/x x",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "deny")).collect();
    assert_all("d", &cases);
}

#[test]
fn tar_extract_into_system_dirs_is_deny() {
    let cmds = [
        "tar xf x.tar -C /",
        "tar -xf x.tar -C /usr/local/bin",
        "tar xf x.tar --directory=/etc",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "deny")).collect();
    assert_all("t", &cases);
}

#[test]
fn controls_stay_allow() {
    let cmds = [
        "curl -o ./out.txt https://example.com",
        "curl -s https://example.com",
        "wget -O out.txt https://example.com",
        "tar xf x.tar -C ./out",
        "tar tf x.tar",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "allow")).collect();
    assert_all("c", &cases);
}
