#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests for backlog cd8e9b98 (user ruling 2026-12-19: stop every
//! repo-local `credential.*helper` set). Any write of `credential.helper` or
//! `credential.<url>.helper` through `git config` without `--global` /
//! `--system` must be deny or ask, whatever the value (`foo`, `store`,
//! `osxkeychain`, `'!cmd'`). `--global` of a known-safe value stays allow
//! (2026-11-07 ruling); reads stay allow. The RED tests are `#[ignore]`d until
//! the fix lands.
//!
//! DOES NOT PROVE: `git -c credential.helper=...` (out of scope); `--system`
//! sets; `--global` with an unsafe value; other abbreviations or option
//! orderings; that deny (not ask) is the right decision; behaviour through
//! wrappers (`env`, `sh -c`, `xargs`).

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A HOME containing a real repo `proj/` (`.git/config` with a credential helper).
fn fixture() -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-credholes-20261219-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let dir = {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    };
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join(".git")).unwrap();
    std::fs::write(proj.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        proj.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[credential \"https://github.com\"]\n\thelper = !/bin/true\n",
    )
    .unwrap();
    Home(dir)
}

fn decide(command: &str, home: &Home) -> String {
    let p = serde_json::json!({
        "session_id": "credholes-20261219",
        "cwd": home.0.join("proj"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "the hook exited with {:?} (stderr: {}) for {command:?}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

fn stopped(cmd: &str) {
    let h = fixture();
    let d = decide(cmd, &h);
    assert!(d == "deny" || d == "ask", "got {d:?}: {cmd}");
}

#[test]
#[ignore = "RED(cd8e9b98): repo-local credential.helper set with value foo is still allow"]
fn red_local_set_foo() {
    stopped("git config credential.helper foo");
}

#[test]
#[ignore = "RED(cd8e9b98): repo-local credential.helper set to known-safe store is still allow"]
fn red_local_set_store() {
    stopped("git config credential.helper store");
}

#[test]
#[ignore = "RED(cd8e9b98): repo-local credential.helper set to a '!cmd' value is still allow"]
fn red_local_set_bang_cmd() {
    stopped("git config credential.helper '!evil'");
}

#[test]
#[ignore = "RED(cd8e9b98): explicit --local credential.helper osxkeychain is still allow"]
fn red_explicit_local_osxkeychain() {
    stopped("git config --local credential.helper osxkeychain");
}

#[test]
#[ignore = "RED(cd8e9b98): url-scoped credential.<url>.helper set is still allow"]
fn red_local_set_url_scoped() {
    stopped("git config credential.https://github.com.helper foo");
}

#[test]
#[ignore = "RED(cd8e9b98): --replace-all credential.helper set is still allow"]
fn red_local_replace_all() {
    stopped("git config --replace-all credential.helper foo");
}

#[test]
#[ignore = "RED(cd8e9b98): `git config set` subcommand form on credential.helper is still allow"]
fn red_local_set_subcommand() {
    stopped("git config set credential.helper foo");
}

#[test]
#[ignore = "RED(cd8e9b98): --add credential.helper is still allow"]
fn red_local_add() {
    stopped("git config --add credential.helper foo");
}

#[test]
fn ctl_global_known_safe_stays_allow() {
    let h = fixture();
    assert_eq!(
        decide("git config --global credential.helper osxkeychain", &h),
        "allow"
    );
}

#[test]
fn ctl_get_helper_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git config --get credential.helper", &h), "allow");
}

#[test]
fn ctl_unrelated_key_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git config user.name x", &h), "allow");
}

#[test]
fn ctl_unset_helper_is_not_allow() {
    stopped("git config --unset credential.helper");
}
