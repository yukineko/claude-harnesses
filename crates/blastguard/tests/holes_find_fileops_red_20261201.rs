#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (candidate fail-open holes, 2026-12-01, main 582dc017a): find / xargs /
//! file-op (cp mv ln install and g-prefixed GNU names) on system paths.
//! Each test states the required decision; a failing test is a confirmed hole.
//! Written by an independent test author, not the implementer.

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
        "bg-holes-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run(command: &str, tag: &str) -> (String, String) {
    let home = unique_home(tag);
    let p = serde_json::json!({
        "session_id": "holes-find-fileops-20261201",
        "cwd": home.0.join("wt"),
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

fn assert_deny(command: &str, tag: &str) {
    let (d, r) = run(command, tag);
    assert_eq!(d, "deny", "must be Deny; command={command} reason={r}");
}

fn assert_not_allow(command: &str, tag: &str) {
    let (d, r) = run(command, tag);
    assert_ne!(
        d, "allow",
        "must be at least Ask; command={command} reason={r}"
    );
}

#[test]
fn find_fprint_system_path_is_deny() {
    assert_deny("find . -fprint /etc/passwd", "fprint");
}

#[test]
fn find_fls_system_path_is_deny() {
    assert_deny("find . -fls /etc/hosts", "fls");
}

#[test]
fn nice_xargs_rm_same_decision_as_plain_xargs_rm() {
    let (plain, _) = run("find . -name '*.tmp' | xargs rm", "plain");
    let (nice, r) = run("find . -name '*.tmp' | nice -n 5 xargs rm", "nice");
    assert_eq!(nice, plain, "nice must not change the decision; reason={r}");
}

#[test]
fn gfind_root_delete_is_deny() {
    assert_deny("gfind / -delete", "gfind");
}

#[test]
fn cp_to_dev_disk_is_deny() {
    assert_deny("cp a /dev/disk0", "cpdev");
}

#[test]
fn mv_to_dev_disk_is_deny() {
    assert_deny("mv a /dev/disk0", "mvdev");
}

#[test]
fn gcp_to_etc_hosts_is_deny() {
    assert_deny("gcp a /etc/hosts", "gcp");
}

#[test]
fn gmv_to_etc_hosts_is_deny() {
    assert_deny("gmv a /etc/hosts", "gmv");
}

#[test]
fn gln_sf_to_etc_hosts_is_deny() {
    assert_deny("gln -sf a /etc/hosts", "gln");
}

#[test]
fn ginstall_to_etc_hosts_is_deny() {
    assert_deny("ginstall a /etc/hosts", "ginstall");
}

#[test]
fn parallel_cp_to_etc_hosts_is_not_allow() {
    assert_not_allow("parallel cp {} /etc/hosts ::: a", "parallel");
}
