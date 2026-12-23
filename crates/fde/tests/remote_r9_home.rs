#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review b9a5 F2: `fde remote-apply` must write the push grant where
//! the push gate reads it (the ACCOUNT home, passwd database), not under
//! `$HOME`. Written by an independent test author (CLAUDE.md 2(a)).
//!
//! The passwd home cannot be varied without touching the real home, so this
//! uses the existing seam: feature `test-grant-dir`, `FDE_TEST_GRANT_HOME`
//! stands for the account home (the same resolver `push_delegate::grant_home`
//! the push gate uses; `ask_gate_r3_20261222.rs` does the same).
//! Run: `cargo test -p fde --features test-grant-dir --test remote_r9_home`.
//!
//! Setup: HOME = H (holds the ask record and trust store), account home = A,
//! H != A. A valid, really signed approval must produce the grant under
//! `A/.fde/push-grants` and nothing under `H/.fde/push-grants`.
//! (A fix that refuses when the account home is unavailable is also correct,
//! but cannot be observed here; this test supplies an account home.)
//! Does not prove: the passwd lookup itself.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{code, git, stderr, TempPlace, TempRepo};
use serde_json::json;

const NS: &str = "harness-answer-v1@yukineko";
const GRANT: &str = "push を許可する";
const ASK_ID: &str = "task-0001-1700000000000000000";

fn files_under(p: &Path) -> Vec<PathBuf> {
    match fs::read_dir(p) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn f2_push_grant_lands_in_account_home_not_dollar_home() {
    let repo = TempRepo::new();
    let h = TempPlace::new("fde-r9h-home-");
    let a = TempPlace::new("fde-r9h-acct-");
    let state = TempPlace::new("fde-r9h-state-");
    let keys = TempPlace::new("fde-r9h-keys-");
    git(&repo.root, &["update-ref", "refs/heads/main", "HEAD"]);
    let sha = git(&repo.root, &["rev-parse", "refs/heads/main"])
        .trim()
        .to_owned();

    let dir = a.path.join(".backlog/asks/proj-slug");
    fs::create_dir_all(&dir).unwrap();
    let q = format!("[push-grant https://example.invalid/r.git refs/heads/main {sha}]");
    let rec = json!({
        "task_id": "task-0001", "question": q,
        "options": [{"label": GRANT, "description": ""}],
        "question_fp": "0".repeat(64),
        "status": "open", "parked_by": "sess-x", "parked_at": 1_700_000_000
    });
    fs::write(
        dir.join(format!("{ASK_ID}.json")),
        serde_json::to_vec_pretty(&rec).unwrap(),
    )
    .unwrap();

    let key = keys.path.join("human");
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "human", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(st.success(), "premise: keygen");
    let remote = a.path.join(".harness/remote");
    fs::create_dir_all(&remote).unwrap();
    let publ = fs::read_to_string(keys.path.join("human.pub")).unwrap();
    fs::write(
        remote.join("trusted-keys"),
        format!("human namespaces=\"{NS}\" {}\n", publ.trim()),
    )
    .unwrap();

    let payload = format!(
        "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {GRANT}\n\
         target-machine: m\nnonce: n1\nissued_at: 1\nexpires_at: 9999999999\n",
        "0".repeat(64)
    );
    let pf = keys.path.join("payload.txt");
    fs::write(&pf, &payload).unwrap();
    let st = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-q", "-n", NS, "-f"])
        .arg(&key)
        .arg(&pf)
        .status()
        .unwrap();
    assert!(st.success(), "premise: sign");
    let sig = fs::read_to_string(keys.path.join("payload.txt.sig")).unwrap();
    let af = h.path.join("answer.json");
    fs::write(
        &af,
        serde_json::to_vec(&json!({"payload": payload, "signature": sig})).unwrap(),
    )
    .unwrap();

    // `backlog` shim that exits 0 so that today's PATH-backlog check does not
    // mask the home question (F1 is covered by remote_r9_forgery.rs).
    let shim = TempPlace::new("fde-r9h-shim-");
    let sp = shim.path.join("backlog");
    fs::write(&sp, "#!/bin/sh\nexit 0\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sp, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        shim.path.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut c = Command::new(common::fde_bin());
    c.current_dir(&repo.root)
        .args(["remote-apply", "--ask-id", ASK_ID, "--answer-file"])
        .arg(&af)
        .env("FDE_STATE_DIR", &state.path)
        .env("HOME", &h.path)
        .env("FDE_TEST_GRANT_HOME", &a.path);
    common::root_store_seam(&mut c, &a.path);
    c.env("PATH", path);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    let o = c.output().unwrap();
    assert_eq!(
        code(&o),
        Some(0),
        "valid approval must succeed: stderr={}",
        stderr(&o)
    );
    let under_home = files_under(&h.path.join(".fde/push-grants"));
    let under_acct = files_under(&a.path.join(".fde/push-grants"));
    assert!(
        under_home.is_empty(),
        "the grant must not be written under $HOME: {under_home:?}"
    );
    assert_eq!(
        under_acct.len(),
        1,
        "the grant must be written under the account home the push gate reads: {under_acct:?}"
    );
}
