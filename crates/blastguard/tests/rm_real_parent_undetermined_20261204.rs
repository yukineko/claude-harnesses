#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! rm protected-path check through the canonicalised parent directory:
//! the two non-hit outcomes of resolving the parent.
//!
//! * parent does not exist (`NotFound`) -> determined, no real directory to be
//!   a symlink into a protected one -> an unprotected literal path stays Allow.
//! * parent cannot be resolved for another reason (here: a directory above it
//!   with mode 000 -> EACCES) -> undetermined -> never Allow.
//!
//! AUTHORED BY THE IMPLEMENTER (not an independent author): the EACCES test in
//! particular needs an independent review. DOES NOT PROVE: symlink loops, ENOTDIR.

#[path = "support/bounded.rs"]
mod bounded;

use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn decide(root: &PathBuf, cwd: &PathBuf, command: &str) -> (String, String) {
    let p = json!({
        "hook_event_name": "PreToolUse",
        "session_id": "5d0c1f0e-aaaa-4bbb-8ccc-000000000005",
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
        .env_remove("CLAUDE_PROJECT_DIR")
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
    let root = std::env::temp_dir().join(format!("bg-rpu-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj = root.join("proj");
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    (root, proj)
}

#[test]
fn rm_with_missing_parent_and_unprotected_literal_stays_allow() {
    let (root, proj) = fresh("notfound");
    let cmd = format!("rm {}/no-such-dir/f.txt", root.join("scratch").display());
    let (d, k) = decide(&root, &proj, &cmd);
    assert_eq!(
        d, "allow",
        "NotFound parent is determined, not undetermined: {d} {k}"
    );
}

#[test]
fn rm_with_unresolvable_parent_is_not_allow() {
    let (root, proj) = fresh("eacces");
    let outer = root.join("outer");
    std::fs::create_dir_all(outer.join("inner")).unwrap();
    std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Running as root would ignore the mode; then nothing is measured here.
    let measured = std::fs::canonicalize(outer.join("inner")).is_err();
    let cmd = format!("rm {}/inner/f.txt", outer.display());
    let (d, k) = decide(&root, &proj, &cmd);
    std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        measured,
        "chmod 000 did not make the parent unresolvable; test measures nothing"
    );
    assert_ne!(d, "allow", "unresolvable parent must not be Allow: {d} {k}");
}
