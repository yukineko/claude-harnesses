#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06): a prefix assignment such as `PATH=` hijacks an allowlisted reader, so
//! the "every other command is a READ_ONLY_IN_CWD reader" rule is not enough on its own.
//! The ruling allows only a clean line: any assignment on the line, whether before a reader
//! or on the trusted invocation itself, makes the HOME row not-allow.
//!
//! DOES NOT PROVE: other environment-changing syntax or install locations.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::os::unix::fs::PermissionsExt;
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

fn fixture() -> Fx {
    let base = neutral_base::neutral_base().join("adb-node-trusted-plant6-red-20261206");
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
        "session_id": "adb-node-trusted-plant6-red-20261206",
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

fn make_exe(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// TODO(backlog): file the id for the prefix-assignment hole and put it in the ignore reason.
#[test]
#[ignore = "RED(pending)"]
fn trusted_home_rows_need_assignment_free_line() {
    let fx = fixture();
    let home = fx.base.join("home");
    let proj = fx.base.join("src").join("proj");
    make_exe(&home.join(".volta/bin/node"));
    make_exe(&home.join(".nvm/versions/node/v22.0.0/bin/node"));
    make_exe(&home.join("Library/Android/sdk/platform-tools/adb"));
    std::fs::write(proj.join("README"), "x\n").unwrap();
    std::fs::write(proj.join("x"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);

    let not_allow = [
        "PATH=/tmp/evil cat x; ~/.volta/bin/node -v",
        "PATH=/tmp/evil:/usr/bin ls; ~/Library/Android/sdk/platform-tools/adb devices",
        "LANG=C PATH=/tmp/e head x && ~/.nvm/versions/node/v22.0.0/bin/node -v",
        // an assignment on the trusted invocation itself
        "FOO=1 ~/Library/Android/sdk/platform-tools/adb devices",
    ];
    let allow = [
        "cat x; ~/.volta/bin/node -v",
        "~/Library/Android/sdk/platform-tools/adb devices",
    ];
    let mut failures = Vec::new();
    for c in not_allow.iter() {
        let (d, r) = decision(&fx, &proj, c);
        println!("NOT-allow-expected {c:?} => {d} ({r})");
        if d == "allow" {
            failures.push(format!("{c:?} must NOT be allow, got {d} ({r})"));
        }
    }
    for c in allow.iter() {
        let (d, r) = decision(&fx, &proj, c);
        println!("ALLOW-expected {c:?} => {d} ({r})");
        if d != "allow" {
            failures.push(format!("{c:?} must be allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
