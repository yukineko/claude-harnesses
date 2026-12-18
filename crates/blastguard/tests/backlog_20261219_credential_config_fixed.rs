#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! GREEN pins for the credential_config holes closed in blastguard 0.2.1695
//! (bf9741d0: bare `--remove-section credential`; ebb70da7: abbreviated long
//! options `--unset-a` / `--remove-sec`). Their RED repros are the ignored
//! tests in `backlog_20261219_credential_config_holes.rs` (written by an
//! independent agent, observed failing: 4 failed). They are pinned here in a
//! new file because the test-weakening gate cannot judge edits to that file's
//! `macro_rules!` invocations (UNDETERMINED), so it is left as it was.
//!
//! DOES NOT PROVE: the value-carrying SET path (`--replace-all K foo`,
//! `git config credential.helper foo`), which is still Allow and refiled;
//! other abbreviations; that deny (not ask) is the right decision.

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
fn h1_remove_section_bare_is_stopped() {
    stopped("git config --remove-section credential");
}

#[test]
fn h2_unset_all_abbrev_is_stopped() {
    stopped("git config --unset-a credential.helper");
}

#[test]
fn h2_remove_section_abbrev_is_stopped() {
    stopped("git config --remove-sec credential.https://github.com");
}

#[test]
fn ctl_get_bare_section_word_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git config --get credential.helper", &h), "allow");
}

#[test]
fn ctl_unrelated_value_named_credential_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git config user.name credential", &h), "allow");
}
