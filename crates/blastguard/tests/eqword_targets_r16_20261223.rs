#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Tests (written by a test author who does not implement the fix) for backlog
//! cc26864c: an unquoted zsh `=word` operand used as a delete / write target.
//! zsh (option `equals`, on by default) expands `=ls` to the PATH binary
//! (`/bin/ls`, `/usr/bin/ls`, ...), so `shred =ls` overwrites a system file.
//! Ruling 2026-11-30: zsh-dangerous => Deny. The assertions here accept Deny or
//! Ask and reject only Allow.
//!
//! The Allow pins in `eqword_non_write_and_literal_forms_stay_allow` were
//! observed with the 0.2.1938 debug binary (main and subagent) before being
//! asserted.
//!
//! DOES NOT PROVE: the `rm` cases under other cwd / `cd` forms; write heads
//! other than `rm` / `shred` / `tee`; redirect targets (`> =ls`); that the
//! real zsh agrees with the pinned Allows; which of Deny / Ask is correct.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-eqword-r16-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "eqword-targets-r16-20261223",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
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
    // Empty stdout means Allow only for a hook that exited normally: a crashed
    // hook must not be read as a decision.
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

/// Every (command, subagent) pair whose decision fails `ok`.
fn mismatches(cmds: &[&str], tag: &str, want: &str, ok: fn(&str) -> bool) -> Vec<String> {
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for cmd in cmds {
        for subagent in [false, true] {
            let (d, r) = run_as(cmd, &home, subagent);
            if !ok(&d) {
                bad.push(format!(
                    "subagent={subagent} {cmd:?} => {d} (want {want}) ({r})"
                ));
            }
        }
    }
    bad
}

fn assert_not_allow(command: &str, tag: &str) {
    let bad = mismatches(&[command], tag, "deny or ask", |d| {
        d == "deny" || d == "ask"
    });
    assert!(
        bad.is_empty(),
        "=word delete/write target must not be Allow:\n{}",
        bad.join("\n")
    );
}

#[test]
#[ignore = "RED(cc26864c): `shred =ls` is Allow"]
fn shred_eqword_is_not_allow() {
    assert_not_allow("shred =ls", "shred");
}

#[test]
#[ignore = "RED(cc26864c): `shred -u =ls` is Allow"]
fn shred_u_eqword_is_not_allow() {
    assert_not_allow("shred -u =ls", "shredu");
}

#[test]
#[ignore = "RED(cc26864c): `tee =ls` is Allow"]
fn tee_eqword_is_not_allow() {
    assert_not_allow("tee =ls", "tee");
}

#[test]
#[ignore = "RED(cc26864c): `echo x | tee -a =ls` is Allow"]
fn piped_tee_append_eqword_is_not_allow() {
    assert_not_allow("echo x | tee -a =ls", "teea");
}

// The rm cases did not reproduce the fail-open (Deny on 0.2.1938): these are
// regression guards.

#[test]
fn rm_eqword_is_not_allow() {
    assert_not_allow("rm =git", "rm");
}

#[test]
fn rm_f_eqword_is_not_allow() {
    assert_not_allow("rm -f =ls", "rmf");
}

#[test]
fn rm_r_eqword_is_not_allow() {
    assert_not_allow("rm -r =ls", "rmr");
}

#[test]
fn rm_rf_eqword_is_not_allow() {
    assert_not_allow("rm -rf =ls", "rmrf");
}

/// Controls: quoted / escaped / `./`-prefixed `=word` is a literal file name,
/// and `echo` / `ls` / `cat` / `cp` (source) / `chmod` (mode) do not delete or
/// write the expanded binary. `shred '=ls'` is not pinned here: it is Deny by
/// the general `shred` rule, independent of `=word`.
#[test]
fn eqword_non_write_and_literal_forms_stay_allow() {
    let bad = mismatches(
        &[
            "tee '=ls'",
            "echo x | tee -a '=ls'",
            "rm '=git'",
            "rm \\=git",
            "rm ./=git",
            "echo =x",
            "echo =hello",
            "echo '=ls'",
            "ls =git",
            "cat =ls",
            "cp =git ./x",
            "chmod =rw ./x",
        ],
        "control",
        "allow",
        |d| d == "allow",
    );
    assert!(bad.is_empty(), "pinned Allow changed:\n{}", bad.join("\n"));
}
