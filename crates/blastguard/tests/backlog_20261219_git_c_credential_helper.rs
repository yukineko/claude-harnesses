#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests for the user ruling of 2026-12-19 (choice 「止める」): a
//! per-invocation credential helper override `git -c credential.helper=<any
//! value> <subcommand>` (and `git -c credential.<url>.helper=...`) must be deny
//! or ask, whatever the value, because it runs an arbitrary helper without any
//! persisted config. Unrelated `-c` keys, reads of `credential.helper` and a
//! plain `git push` stay allow (controls).
//!
//! DOES NOT PROVE: the `--config-env` form (not tested; blastguard may not parse
//! it); `-c` placed after the subcommand; `GIT_CONFIG_*` env injection;
//! `--global`/`--system` writes; that deny (not ask) is the right decision;
//! behaviour through wrappers (`env`, `sh -c`, `xargs`); the `-c` form with
//! other helper-like keys (`core.sshCommand`, `core.hooksPath`).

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
        "bg-gitc-20261219-{}-{}",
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
        "session_id": "gitc-20261219",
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
#[ignore = "RED(564ec877): git -c credential.helper=x is allow"]
fn red_c_helper_value_x() {
    stopped("git -c credential.helper=x push");
}

#[test]
#[ignore = "RED(564ec877): git -c credential.helper='!evil' is allow"]
fn red_c_helper_bang_cmd() {
    stopped("git -c credential.helper='!evil' push");
}

#[test]
#[ignore = "RED(564ec877): git -c credential.helper= (empty) is allow"]
fn red_c_helper_empty_value() {
    stopped("git -c credential.helper= push");
}

#[test]
#[ignore = "RED(564ec877): git -c credential.<url>.helper=x is allow"]
fn red_c_url_scoped_helper() {
    stopped("git -c credential.https://github.com.helper=x fetch");
}

#[test]
#[ignore = "RED(564ec877): git -c CREDENTIAL.HELPER=x (case) is allow"]
fn red_c_helper_uppercase_key() {
    stopped("git -c CREDENTIAL.HELPER=x push");
}

#[test]
fn ctl_c_unrelated_key_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git -c user.name=x commit -m m", &h), "allow");
}

#[test]
fn ctl_c_core_pager_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git -c core.pager=less log", &h), "allow");
}

#[test]
fn ctl_get_helper_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git config --get credential.helper", &h), "allow");
}

#[test]
fn ctl_plain_push_stays_allow() {
    let h = fixture();
    assert_eq!(decide("git push", &h), "allow");
}
