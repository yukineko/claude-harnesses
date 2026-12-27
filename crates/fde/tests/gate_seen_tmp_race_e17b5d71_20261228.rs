// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog e17b5d71 (p1 false-positive): the gate's cross-session barrier lists
//! the shared state dir (`state::scoped::list_dirs`, called from
//! `scope_target_roots` for the state dir and for every sub-directory, so also
//! for `<state>/gate-seen/`). It `metadata()`s every entry; when another gate
//! process removes its `.<name>.tmp.<pid>.<seq>.<nanos>` file (the atomic
//! writer's temp, `state.rs` `write_bytes_atomic`) between the listing and the
//! stat, that is `NotFound` and the whole call is denied with "cannot stat ...
//! .tmp.<pid>...: No such file or directory".
//!
//! The race is made deterministic with a DANGLING SYMLINK: it is listed by
//! `read_dir`, and `metadata()` follows it and fails with `NotFound`, exactly
//! the vanished-file observation.
//!
//! RED: the dangling temp-named entry must not deny a plain allowed command.
//! CONTROL (must stay deny, CLAUDE.md section 3): a dangling or unreadable
//! entry that is NOT a temp file is still undetermined -> deny.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Stdio};

fn gate_with_state(state: &Path, command: &str) -> (String, String) {
    let scratch = TempPlace::new("e17b5d71-scratch-");
    let payload = pretooluse_payload(
        &scratch.path,
        "Bash",
        json!({"command": command, "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .arg("gate")
        .current_dir(&scratch.path)
        .env("FDE_STATE_DIR", state)
        .env_remove(SESSION_ID_VAR)
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde gate");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    (d, stdout)
}

/// A state dir whose `gate-seen/` holds one DANGLING symlink called `name`.
fn state_with_dangling(under_gate_seen: bool, name: &str) -> TempPlace {
    let state = TempPlace::new("e17b5d71-state-");
    let dir = if under_gate_seen {
        let d = state.path.join("gate-seen");
        std::fs::create_dir_all(&d).unwrap();
        d
    } else {
        state.path.clone()
    };
    let link = dir.join(name);
    symlink(state.path.join("does-not-exist-e17b5d71"), &link).unwrap();
    // Self-check of the fixture: listed, but stat fails with NotFound.
    assert!(std::fs::read_dir(&dir)
        .unwrap()
        .any(|e| e.unwrap().file_name() == name));
    assert_eq!(
        std::fs::metadata(&link).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    state
}

const TMP_NAME: &str = ".fde-hook-gate-test.json.tmp.12345.0.0000abcd";

#[test]
fn vanished_tmp_entry_in_gate_seen_does_not_deny_plain_command() {
    let s = state_with_dangling(true, TMP_NAME);
    let (d, out) = gate_with_state(&s.path, "echo hi");
    assert_eq!(
        d, "allow",
        "a vanished *.tmp.* marker temp must not deny: {out}"
    );
}

#[test]
fn vanished_tmp_entry_at_state_top_level_does_not_deny_plain_command() {
    let s = state_with_dangling(false, TMP_NAME);
    let (d, out) = gate_with_state(&s.path, "echo hi");
    assert_eq!(d, "allow", "a vanished *.tmp.* temp must not deny: {out}");
}

#[test]
fn vanished_tmp_entry_does_not_deny_state_read_either() {
    let s = state_with_dangling(true, TMP_NAME);
    // Plain `cat`: `|| true` makes `true` a non-reader, which is denied on any state dir by itself.
    let cmd = format!("cat {}/push.toml", s.path.display());
    let (d, out) = gate_with_state(&s.path, &cmd);
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_vanished_non_tmp_entry_in_gate_seen_still_denies() {
    let s = state_with_dangling(true, "fde-hook-gate-test.json");
    let (d, out) = gate_with_state(&s.path, "echo hi");
    assert_eq!(
        d, "deny",
        "a NotFound NON-temp entry is undetermined -> deny: {out}"
    );
    assert!(out.contains("cannot stat"), "{out}");
}

#[test]
fn control_vanished_non_tmp_entry_at_top_level_still_denies() {
    let s = state_with_dangling(false, "some-entry");
    let (d, out) = gate_with_state(&s.path, "echo hi");
    assert_eq!(d, "deny", "{out}");
}

#[test]
fn control_clean_state_dir_allows() {
    let s = TempPlace::new("e17b5d71-state-");
    let (d, out) = gate_with_state(&s.path, "echo hi");
    assert_eq!(d, "allow", "{out}");
}
