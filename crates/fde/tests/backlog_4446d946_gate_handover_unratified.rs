// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4446d946 (RED): while a target is unratified, `fde gate` denies the
//! session-master's lone `fde run handover --to <SESSION>`, so a target left by
//! a stale session cannot be taken over. Who may hand over is judged by the
//! `fde` binary itself (owner / session-master).
//!
//! Also guards: forms that must stay denied, and that the binary refuses a
//! third session. What each test proves is written on the test. A lone
//! `fde status <target>` was already allowed when this was written.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::{
    code, fde_bin, pretooluse_payload, run_fde_with_env, show, snapshot_files, stderr, stdout,
    Engagement, TempPlace, SESSION_ID_VAR,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MASTER: &str = "sess-m";

/// An unratified target whose repo group names [`MASTER`] as session-master.
fn unratified_with_master() -> (Engagement, TempPlace) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let home = TempPlace::new("fde-4446-master-");
    let common_dir = std::fs::canonicalize(e.root().join(".git")).unwrap();
    let key: String = Sha256::digest(common_dir.to_str().unwrap().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = home.path.join("groups").join(&key[..16]);
    std::fs::create_dir_all(&dir).unwrap();
    let body = json!({"master": MASTER, "sessions": {}, "queue": []});
    std::fs::write(dir.join("state.json"), body.to_string()).unwrap();
    (e, home)
}

/// The gate's decision for `cmd` run by the session-master from `cwd`.
fn gate_decision_for_master(
    e: &Engagement,
    home: &TempPlace,
    cwd: &Path,
    cmd: &str,
) -> Option<String> {
    let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }))
        .replace("fde-hook-gate-test", MASTER);
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("SESSION_MASTER_HOME", &home.path)
        .env("CLAUDE_CODE_SESSION_ID", MASTER)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("gate runs");
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("gate output is not JSON ({err}): {}", show(&out)));
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .map(str::to_string)
}

fn assert_allowed_for_master(e: &Engagement, home: &TempPlace, cwd: &Path, cmd: &str) {
    assert_eq!(
        gate_decision_for_master(e, home, cwd, cmd).as_deref(),
        Some("allow"),
        "the session-master's lone `{cmd}` must be allowed"
    );
}

/// Proves: the gate allows the master's lone handover from inside the target.
/// Does not prove: that the handover succeeds, or anything about other forms.
#[test]
fn master_lone_handover_inside_unratified_target_is_allowed() {
    let (e, home) = unratified_with_master();
    let root = e.root().to_path_buf();
    assert_allowed_for_master(&e, &home, &root, "fde run handover --to sess-c");
}

/// Proves: the gate allows the form that names the target before `--to`, from
/// outside it. Does not prove: the handover itself, or `--by-ask`.
#[test]
fn master_lone_handover_naming_unratified_target_is_allowed() {
    let (e, home) = unratified_with_master();
    let cwd = e.spec_dir.path.clone();
    let cmd = format!("fde run handover {} --to sess-c", e.root().display());
    assert_allowed_for_master(&e, &home, &cwd, &cmd);
}

// ------------------------------------------------------- guards: still denied

/// The gate still denies `cmd`, run by the session-master inside the unratified
/// target.
fn assert_denied_for_master(cmd: &str) {
    let (e, home) = unratified_with_master();
    let root = e.root().to_path_buf();
    assert_eq!(
        gate_decision_for_master(&e, &home, &root, cmd).as_deref(),
        Some("deny"),
        "`{cmd}` must stay denied"
    );
}

// Each test below proves: the gate denies this one form on an unratified
// target, even for the session-master. Does not prove: other malformed forms,
// or why it is denied. All of them already pass before the fix (regression
// guards), so none of them shows that the fix works.

/// Proves: an extra positional word is denied.
#[test]
fn handover_with_extra_positional_is_denied() {
    assert_denied_for_master("fde run handover --to s1 a b");
}

/// Proves: the form without `--to` is denied.
#[test]
fn handover_without_to_flag_is_denied() {
    assert_denied_for_master("fde run handover s1");
}

/// Proves: a word containing `ratify` is denied.
#[test]
fn handover_with_ratify_word_is_denied() {
    assert_denied_for_master("fde run handover --to ratify");
}

/// Proves: `--to` with no session is denied.
#[test]
fn handover_without_session_is_denied() {
    assert_denied_for_master("fde run handover --to");
}

/// Proves: an option outside the allowed set (`--spec`) is denied.
#[test]
fn handover_with_unknown_option_is_denied() {
    assert_denied_for_master("fde run handover --to s1 --spec x");
}

/// Proves: a chained command is denied.
#[test]
fn chained_handover_is_denied() {
    assert_denied_for_master("fde run handover --to s1; echo x");
}

/// Proves: a session given by expansion is denied.
#[test]
fn handover_with_expanded_session_is_denied() {
    assert_denied_for_master("fde run handover --to $S");
}

/// Proves: `fde run classify` stays denied.
#[test]
fn run_classify_is_denied() {
    assert_denied_for_master("fde run classify");
}

/// Proves: bare `fde run` stays denied.
#[test]
fn bare_fde_run_is_denied() {
    assert_denied_for_master("fde run");
}

// --------------------------------------------------- guard: the binary refuses

/// Every `owner.json` under the state dir, with its bytes.
fn owner_records(state: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    snapshot_files(state)
        .into_iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n == "owner.json"))
        .collect()
}

/// Proves: on an unratified target, the `fde` binary itself (no gate involved)
/// exits non-zero for a session that is neither owner nor session-master and
/// leaves `owner.json` unchanged; the same command by the session-master
/// succeeds, so the refusal is about who calls. Does not prove: the gate's
/// decision, the `--by-ask` path, or an unowned (legacy) target.
#[test]
fn handover_by_third_session_is_refused_by_the_binary() {
    let (e, home) = unratified_with_master();
    let root = e.root().to_path_buf();
    let handover_as = |session: &str| {
        run_fde_with_env(
            &root,
            &e.state.path,
            &["run", "handover", "--to", "sess-c"],
            &[
                (SESSION_ID_VAR, Path::new(session)),
                ("SESSION_MASTER_HOME", &home.path),
            ],
        )
    };
    let before = owner_records(&e.state.path);
    assert_eq!(before.len(), 1, "fixture: one owner record");

    let refused = handover_as("sess-x");
    assert!(
        matches!(code(&refused), Some(c) if c != 0),
        "a third session must be refused: {}",
        show(&refused)
    );
    assert!(
        format!("{}{}", stdout(&refused), stderr(&refused)).contains("its owner"),
        "refused for ownership, not for another reason: {}",
        show(&refused)
    );
    assert_eq!(owner_records(&e.state.path), before, "owner unchanged");

    let ok = handover_as(MASTER);
    assert_eq!(code(&ok), Some(0), "control: the master may: {}", show(&ok));
}
