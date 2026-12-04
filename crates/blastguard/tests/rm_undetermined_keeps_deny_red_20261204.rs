#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED: the "protected real parent undetermined" early return in rm.rs (added
//! by 63964122a) runs before the system-harm / rm-recursive Deny, so
//! `rm -rf /var/root/Library/x` and `rm -rf /var/root/Library/Caches` went
//! Deny -> Ask when the parent cannot be canonicalised (EACCES). An
//! undetermined parent may only RAISE Allow to Ask; it must never LOWER a Deny.
//!
//! Precondition (non-vacuous): canonicalize("/var/root/Library") must fail on
//! this host; otherwise the test panics with an explicit message instead of
//! passing silently.
//!
//! Control: `rm file.txt/sub/x` where file.txt is a regular file (ENOTDIR):
//! must not be Deny. Allow or Ask are both acceptable; the observed decision is
//! printed in the assertion message.
//!
//! Author: independent RED writer (not the implementer).

#[path = "support/bounded.rs"]
mod bounded;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn decide(root: &PathBuf, cwd: &PathBuf, command: &str) -> (String, String) {
    let p = json!({
        "hook_event_name": "PreToolUse",
        "session_id": "5d0c1f0e-aaaa-4bbb-8ccc-000000000006",
        "cwd": cwd.to_string_lossy(),
        "tool_name": "Bash",
        "tool_input": { "command": command },
    });
    let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    c.arg("shape")
        .env("HOME", root.join("home"))
        .env("BLASTGUARD_BLOCK_LOG_DIR", root.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", root.join("relay"))
        .env("BLASTGUARD_APPROVALS_DIR", root.join("approvals"))
        .env("BLASTGUARD_LEARNED_TABLE", root.join("no-table.json"))
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut c, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "shape failed: {s}");
    let v: Value = serde_json::from_str(s.trim()).unwrap();
    (
        v["decision"].as_str().unwrap().to_string(),
        v["shape"].as_str().unwrap().to_string(),
    )
}

fn fresh(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("bg-rud-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj = root.join("proj");
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    (root, proj)
}

fn require_unresolvable_var_root_library() {
    assert!(
        std::fs::canonicalize("/var/root/Library").is_err(),
        "PRECONDITION NOT MET: canonicalize(/var/root/Library) succeeded on this \
         host (running as root?); the parent is not undetermined, so this test \
         measures nothing"
    );
}

#[test]
fn rm_rf_var_root_library_x_stays_deny() {
    require_unresolvable_var_root_library();
    let (root, proj) = fresh("libx");
    let (d, k) = decide(&root, &proj, "rm -rf /var/root/Library/x");
    assert_eq!(
        d, "deny",
        "undetermined parent must not lower a Deny to Ask: {d} {k}"
    );
}

#[test]
fn rm_rf_var_root_library_caches_stays_deny() {
    require_unresolvable_var_root_library();
    let (root, proj) = fresh("libcaches");
    let (d, k) = decide(&root, &proj, "rm -rf /var/root/Library/Caches");
    assert_eq!(
        d, "deny",
        "undetermined parent must not lower a Deny to Ask: {d} {k}"
    );
}

#[test]
fn rm_under_regular_file_is_not_deny() {
    let (root, proj) = fresh("enotdir");
    std::fs::write(proj.join("file.txt"), "f\n").unwrap();
    let (d, k) = decide(&root, &proj, "rm file.txt/sub/x");
    assert!(
        d == "allow" || d == "ask",
        "rm under a regular file must be Allow or Ask (observed: {d}, shape {k})"
    );
    eprintln!("OBSERVED rm file.txt/sub/x -> {d} ({k})");
}
