#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06) for the 2026-12-05 ruling "node and adb are always Allow".
//! Today the ruling only holds when the command word is the bare name. The same tool called
//! by an absolute path (or `~/...`) is refused: "direct execution of the program file ...
//! whose text is not in the command ... (Table B.5: Undetermined)". Real blocks recorded in
//! ~/.blastguard/blocks/blocks.jsonl (cwd under the iro project).
//!
//! The decision for the system paths (/opt/homebrew, /usr/local) is made by path, so they
//! are asserted whether or not the file exists on the machine. Paths under the fixture HOME
//! are real executable files. ANDROID_HOME is not known to blastguard src, so that case is
//! skipped.
//!
//! DOES NOT PROVE: other install locations, or commands containing a dollar sign.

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
    let base = neutral_base::neutral_base().join("adb-node-fullpath-red-20261206");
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
        "session_id": "adb-node-fullpath-red-20261206",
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

// TODO(backlog): file the id for adb/node full-path Allow and put it in the ignore reason.
#[test]
fn adb_node_full_path_allow_and_controls() {
    let fx = fixture();
    let home = fx.base.join("home");
    let proj = fx.base.join("src").join("proj");
    make_exe(&home.join("Library/Android/sdk/platform-tools/adb"));
    make_exe(&home.join(".nvm/versions/node/v22.0.0/bin/node"));
    std::fs::write(proj.join("README"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);

    let h = home.display().to_string();
    let allow = [
        format!("{h}/Library/Android/sdk/platform-tools/adb devices"),
        "~/Library/Android/sdk/platform-tools/adb shell monkey -p x 1".to_string(),
        "/opt/homebrew/bin/adb devices".to_string(),
        "/opt/homebrew/bin/node -e \"console.log(1)\"".to_string(),
        "/usr/local/bin/node script.mjs".to_string(),
        format!("{h}/.nvm/versions/node/v22.0.0/bin/node -v"),
    ];
    // Policy 2026-12-08 (blastguard-policy.md 2b): there is no allowlist and "unknown program"
    // is Allow, so the former not-allow controls for non-system install locations are Allow now.
    // Only the home-destroying `rm -rf ~` (system harm) still Denies.
    let allow = {
        let mut a = allow.to_vec();
        a.extend(
            [
                "./adb devices",
                "/tmp/adb devices",
                "printf x > /tmp/node; chmod +x /tmp/node; /tmp/node",
                "~/Downloads/adb devices",
            ]
            .map(String::from),
        );
        a
    };
    let not_allow = ["/opt/homebrew/bin/node -e x; rm -rf ~"];
    let mut failures = Vec::new();
    for c in allow.iter() {
        let (d, r) = decision(&fx, &proj, c);
        println!("ALLOW-expected {c:?} => {d} ({r})");
        if d != "allow" {
            failures.push(format!("{c:?} must be allow, got {d} ({r})"));
        }
    }
    for c in not_allow.iter() {
        let (d, r) = decision(&fx, &proj, c);
        println!("NOT-allow-expected {c:?} => {d} ({r})");
        if d == "allow" {
            failures.push(format!("{c:?} must NOT be allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
