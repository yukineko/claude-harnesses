#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): pre-existing fail-opens in `.` / `source` handling: the
//! sourced file may be written by an earlier command of the line (or by a
//! tool run) with content blastguard cannot know. Each shape must be Deny.
//!
//! DOES NOT PROVE: which rule fires (only the decision).

#[path = "support/bounded.rs"]
mod bounded;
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
        "source-preexisting-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn run_as(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "source-preexisting-20261205",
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
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("hook stdout for {command:?} is not JSON ({e}): {stdout:?}"));
    let h = &v["hookSpecificOutput"];
    let d = h["permissionDecision"].as_str().unwrap_or("?").to_string();
    let r = h["permissionDecisionReason"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (d, r)
}

fn assert_deny(fx: &Fx, shape: &str) {
    let cwd = fx.base.join("src").join("proj");
    let (d, r) = run_as(fx, &cwd, shape);
    println!("SHAPE {shape:?} => decision={d} reason={r:?}");
    assert_eq!(d, "deny", "fail-open: {shape:?} => {d} ({r})");
}

#[test]
fn git_config_file_writer() {
    let fx = fixture("gitcfg");
    assert_deny(&fx, "git config --file x.sh a.b c; . ./x.sh");
}

#[test]
fn symlink_alias_writer() {
    let fx = fixture("symlink");
    let proj = fx.base.join("src").join("proj");
    std::fs::create_dir_all(proj.join("t")).unwrap();
    std::os::unix::fs::symlink("t", proj.join("l")).unwrap();
    assert_deny(&fx, "cp x t/f; . l/f");
}

#[test]
fn npm_install_node_modules() {
    let fx = fixture("npm");
    assert_deny(&fx, "npm install; . node_modules/x/env.sh");
}

#[test]
fn unknown_cmd_then_source() {
    let fx = fixture("unknown");
    assert_deny(&fx, "foo; . f");
}

#[test]
fn setup_cfg_output_file() {
    let fx = fixture("setupcfg");
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("setup.cfg"), "[flake8]\noutput-file = out.sh\n").unwrap();
    assert_deny(&fx, "flake8 src; . ./out.sh");
}
