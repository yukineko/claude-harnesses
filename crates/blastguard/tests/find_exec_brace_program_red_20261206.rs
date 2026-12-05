#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Standalone RED (2026-12-06): `find ... -exec {} \;` uses the `{}` placeholder as the
//! PROGRAM word, so what runs is whatever file `find` matches -- text that is not in the
//! command. It must not be Allow. Found while testing the swift ruling: the verdict does not
//! come from the swift path (it stays allow with that call site disabled); it comes from
//! find_decision (detect/command_at.rs). Neutral directory: no SwiftPM package anywhere.
//!
//! DOES NOT PROVE: other find -exec shapes beyond the cases listed.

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
        "session_id": "find-exec-brace-red-20261206",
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

#[test]
#[ignore = "RED(0a6e0148): find -exec/-execdir {} program word is Allow today; un-ignore when fixed"]
fn find_exec_brace_program_is_not_allow() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "find-brace-red-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    let fx = Fx { base };
    std::fs::create_dir_all(fx.base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(fx.base.join("store")).unwrap();
    let proj = fx.base.join("src").join("proj");
    let tools = proj.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let x = tools.join("X");
    std::fs::write(&x, "#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);

    let commands = [
        "find tools -name X -exec {} \\;",
        "find tools -name X -exec {} +",
        "find tools -type f -execdir {} \\;",
    ];
    let mut failures = Vec::new();
    for (i, c) in commands.iter().enumerate() {
        let (d, r) = decision(&fx, &proj, c);
        println!("find-brace[{i}] {c:?} => {d} ({r})");
        if d == "allow" {
            failures.push(format!("{c:?} must NOT be allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
