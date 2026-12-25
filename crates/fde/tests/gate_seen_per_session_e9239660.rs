// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog e9239660: `<state_dir>/gate-seen.json` is shared by all sessions
//! (last writer wins), so an old session's gate makes a new session's
//! `fde ratify --delegated` fail with `gate-version-skew`.
//!
//! The old gate of session B is simulated: the old binary cannot be run, so
//! its marker is written directly, in the format it writes
//! (`{"version","seen_at"}` in `gate-seen.json`).

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::json;

use common::{
    code, fde_bin, parse_resolved, pretooluse_payload, run_fde_with_env, show, stderr,
    target_dir_of, Engagement, SESSION_ID_VAR,
};

const SESSION_A: &str = "fde-session-a-new";
const PREFIX: &str = "fde: gate-version-skew:";

fn as_a(e: &Engagement, args: &[&str]) -> Output {
    run_fde_with_env(
        e.root(),
        &e.state.path,
        args,
        &[(SESSION_ID_VAR, Path::new(SESSION_A))],
    )
}

/// One real `fde gate` evaluation belonging to session A.
fn gate_as_a(e: &Engagement) {
    let file = e.spec_dir.path.join("elsewhere.txt");
    let payload = pretooluse_payload(
        e.root(),
        "Write",
        json!({"file_path": file.to_str().unwrap(), "content": "x"}),
    )
    .replace("fde-hook-gate-test", SESSION_A);
    let mut c = Command::new(fde_bin());
    c.current_dir(&e.spec_dir.path)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.env(SESSION_ID_VAR, SESSION_A);
    let mut child = c.spawn().expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("wait fde gate");
    assert_eq!(code(&out), Some(0), "fixture gate: {}", show(&out));
}

#[test]
#[ignore = "backlog e9239660: RED until fixed"]
fn another_sessions_old_gate_does_not_skew_this_session() {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let (_, key) = parse_resolved(&as_a(&e, &["resolve"]));
    let target_state = target_dir_of(&e.state.path, &key);
    fs::create_dir_all(&target_state).unwrap();
    fs::write(
        target_state.join("target.toml"),
        "ratify = \"delegated-reversible\"\n",
    )
    .unwrap();
    let verdict = e.spec_dir.path.join("verdict.json");
    let body = json!({
        "decision": "ratify",
        "author": "model-author-x",
        "verifier": "model-verifier-y",
        "rationale": "all findings resolved; assumptions reversible",
        "findings": [
            {"id": "F1", "claim": "c", "evidence_quote": "q",
             "status": "CONFIRMED", "resolution": "fixed"}
        ],
    });
    fs::write(&verdict, body.to_string()).unwrap();

    gate_as_a(&e);
    let before = as_a(&e, &["skew"]);
    assert_eq!(code(&before), Some(0), "control: {}", show(&before));

    // Session B's old gate overwrites the shared marker.
    fs::write(
        e.state.path.join("gate-seen.json"),
        json!({"version": "0.0.1", "seen_at": 1_700_000_000u64}).to_string(),
    )
    .unwrap();

    let skew = as_a(&e, &["skew"]);
    let ratify = as_a(
        &e,
        &[
            "ratify",
            "--delegated",
            "--verdict",
            verdict.to_str().unwrap(),
        ],
    );
    assert!(
        !stderr(&ratify).contains(PREFIX),
        "session A's ratify is decided by session B's gate: {}\nskew: {}",
        show(&ratify),
        show(&skew)
    );
    assert_eq!(code(&skew), Some(0), "skew: {}", show(&skew));
    assert_eq!(code(&ratify), Some(0), "ratify: {}", show(&ratify));
}
