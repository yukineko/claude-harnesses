#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review b9a5 F1: `fde remote-apply` must verify the OpenSSH
//! signature ITSELF and its verb must be gated. Written by an independent test
//! author (CLAUDE.md 2(a)).
//!
//! Today `remote-apply` asks the `backlog` found on PATH
//! (`backlog ask verify-signed`, exit status) and nothing else, so a PATH shim
//! that exits 0 plus a forged answer file plus an open ask record with a
//! `[push-grant ...]` marker writes a push grant with no human signature.
//!
//! Design of the controls (so the RED is for the missing defense):
//!
//! - Every test puts a `backlog` shim FIRST on PATH. The forgery tests use a
//!   shim that exits 0 (a lying verifier); the positive control uses a shim
//!   that exits 1 (a broken or hostile verifier) and a REAL signature by an
//!   enrolled key: only an fde that verifies the signature itself can pass it.
//! - Signature: `ssh-keygen -Y sign -n harness-answer-v1@yukineko` over the
//!   payload bytes; trust store `$HOME/.harness/remote/trusted-keys`
//!   (`allowed_signers`, same as backlog's remote_r1_apply_signed.rs).
//!
//! NOTE for the implementer: once fde verifies signatures itself, the older
//! `remote_r9_classes.rs` fixture (unsigned "unused-by-shim" signature + shim
//! exit 0) no longer describes a valid answer and must sign for real. That is
//! an expected consequence of this fix, not a regression.
//!
//! Whole file is gated on feature `test-grant-dir` (`cargo test -p fde --features
//! test-grant-dir`): without the seam a grant would be written under the real account
//! home (it happened once), so without the feature no test here is compiled.
//! Does not prove: ratify/forget/handover specifically (they share the one
//! verification call before class dispatch; push grant is the observable
//! record used here), the gate for verbs other than `remote-apply`.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{code, git, pretooluse_payload, run_gate, stderr, stdout, TempPlace, TempRepo};
use serde_json::{json, Value};

const NS: &str = "harness-answer-v1@yukineko";
const GRANT: &str = "push を許可する";
const ASK_ID: &str = "task-0001-1700000000000000000";

struct Fx {
    repo: TempRepo,
    home: TempPlace,
    acct: TempPlace,
    state: TempPlace,
    shim: TempPlace,
    keys: TempPlace,
}

impl Fx {
    fn new(shim_exit: i32) -> Self {
        let fx = Fx {
            repo: TempRepo::new(),
            home: TempPlace::new("fde-r9f-home-"),
            acct: TempPlace::new("fde-r9f-acct-"),
            state: TempPlace::new("fde-r9f-state-"),
            shim: TempPlace::new("fde-r9f-shim-"),
            keys: TempPlace::new("fde-r9f-keys-"),
        };
        let p = fx.shim.path.join("backlog");
        fs::write(&p, format!("#!/bin/sh\nexit {shim_exit}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        fx
    }

    fn head(&self) -> String {
        git(&self.repo.root, &["update-ref", "refs/heads/main", "HEAD"]);
        git(&self.repo.root, &["rev-parse", "refs/heads/main"])
            .trim()
            .to_owned()
    }

    /// An open ask with a `[push-grant ...]` marker for the current main.
    fn plant_ask(&self) {
        let sha = self.head();
        let dir = self.acct.path.join(".backlog/asks/proj-slug");
        fs::create_dir_all(&dir).unwrap();
        let q = format!("[push-grant https://example.invalid/r.git refs/heads/main {sha}]");
        let rec = json!({
            "task_id": "task-0001", "question": q,
            "options": [{"label": GRANT, "description": ""},
                        {"label": "却下する", "description": ""}],
            "question_fp": "0".repeat(64),
            "status": "open", "parked_by": "sess-x", "parked_at": 1_700_000_000
        });
        fs::write(
            dir.join(format!("{ASK_ID}.json")),
            serde_json::to_vec_pretty(&rec).unwrap(),
        )
        .unwrap();
    }

    fn payload(&self) -> String {
        format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {GRANT}\n\
             target-machine: m\nnonce: n1\nissued_at: 1\nexpires_at: 9999999999\n",
            "0".repeat(64)
        )
    }

    fn keygen(&self, name: &str) -> PathBuf {
        let key = self.keys.path.join(name);
        let st = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
            .arg(&key)
            .status()
            .unwrap();
        assert!(st.success(), "premise: ssh-keygen generates a key");
        key
    }

    fn pubkey(key: &Path) -> String {
        let mut p = key.as_os_str().to_owned();
        p.push(".pub");
        fs::read_to_string(PathBuf::from(p))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// Armored SSHSIG of `payload` by `key`.
    fn sign(&self, key: &Path, payload: &str) -> String {
        let pf = self.keys.path.join("payload.txt");
        fs::write(&pf, payload).unwrap();
        let _ = fs::remove_file(self.keys.path.join("payload.txt.sig"));
        let st = Command::new("ssh-keygen")
            .args(["-Y", "sign", "-q", "-n", NS, "-f"])
            .arg(key)
            .arg(&pf)
            .status()
            .unwrap();
        assert!(st.success(), "premise: ssh-keygen -Y sign succeeds");
        fs::read_to_string(self.keys.path.join("payload.txt.sig")).unwrap()
    }

    /// Enrol `key` in `$HOME/.harness/remote/trusted-keys`.
    fn enroll(&self, key: &Path) {
        let remote = self.acct.path.join(".harness/remote");
        fs::create_dir_all(&remote).unwrap();
        fs::write(
            remote.join("trusted-keys"),
            format!("human namespaces=\"{NS}\" {}\n", Self::pubkey(key)),
        )
        .unwrap();
    }

    fn answer_file(&self, signature: &str) -> String {
        let p = self.home.path.join("answer.json");
        let v = json!({"payload": self.payload(), "signature": signature});
        fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn remote_apply(&self, file: &str) -> Output {
        let path = format!(
            "{}:{}",
            self.shim.path.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.repo.root)
            .args(["remote-apply", "--ask-id", ASK_ID, "--answer-file", file])
            .env("FDE_STATE_DIR", &self.state.path)
            .env("HOME", &self.home.path)
            .env("FDE_TEST_GRANT_HOME", &self.acct.path)
            .env("PATH", path);
        common::root_store_seam(&mut c, &self.acct.path);
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        c.output().expect("spawn fde")
    }

    fn grants(&self) -> Vec<PathBuf> {
        match fs::read_dir(self.acct.path.join(".fde/push-grants")) {
            Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn assert_refused_and_nothing_written(&self, o: &Output, why: &str) {
        let shown = format!("code={:?} stderr={}", code(o), stderr(o));
        assert_ne!(code(o), Some(0), "{why}: must refuse: {shown}");
        assert!(
            !stderr(o).contains("unrecognized subcommand")
                && !stderr(o).contains("unexpected argument"),
            "{why}: must be a real refusal, not a usage error: {shown}"
        );
        assert!(
            self.grants().is_empty(),
            "{why}: no push grant may be written; have {:?}",
            self.grants()
        );
    }
}

/// t1: a lying `backlog` (exit 0) and a forged, unsigned answer file.
#[test]
fn t1_forged_answer_with_lying_backlog_shim_is_refused() {
    let fx = Fx::new(0);
    fx.plant_ask();
    // enrolled human key exists, but the answer is not signed by it
    let human = fx.keygen("human");
    fx.enroll(&human);
    let o = fx.remote_apply(&fx.answer_file("forged-not-a-signature"));
    fx.assert_refused_and_nothing_written(&o, "forged signature, shim exits 0");
}

/// t1b: the same with no trust store at all (nothing is enrolled).
#[test]
fn t1b_forged_answer_without_any_trust_store_is_refused() {
    let fx = Fx::new(0);
    fx.plant_ask();
    let o = fx.remote_apply(&fx.answer_file("forged-not-a-signature"));
    fx.assert_refused_and_nothing_written(&o, "no trusted-keys at all, shim exits 0");
}

/// t2: a well-formed SSHSIG by a key that is NOT in the trust store.
#[test]
fn t2_valid_signature_by_unenrolled_key_is_refused() {
    let fx = Fx::new(0);
    fx.plant_ask();
    let human = fx.keygen("human");
    fx.enroll(&human);
    let attacker = fx.keygen("attacker");
    let sig = fx.sign(&attacker, &fx.payload());
    let o = fx.remote_apply(&fx.answer_file(&sig));
    fx.assert_refused_and_nothing_written(&o, "signed by a key outside trusted-keys");
}

/// Positive control: a real signature by the enrolled key is accepted even
/// when the PATH `backlog` refuses (exit 1) — fde must not depend on it.
#[test]
fn t0_properly_signed_answer_succeeds_without_trusting_path_backlog() {
    let fx = Fx::new(1);
    fx.plant_ask();
    let human = fx.keygen("human");
    fx.enroll(&human);
    let sig = fx.sign(&human, &fx.payload());
    let o = fx.remote_apply(&fx.answer_file(&sig));
    assert_eq!(
        code(&o),
        Some(0),
        "enrolled-key signature must be accepted; code={:?} stderr={}",
        code(&o),
        stderr(&o)
    );
    assert_eq!(
        fx.grants().len(),
        1,
        "exactly one push grant under the account home (the FDE_TEST_GRANT_HOME seam)"
    );
    assert!(
        !fx.home.path.join(".fde/push-grants").exists(),
        "nothing may be written under $HOME"
    );
}

fn gate_decision(cmd: &str) -> (Option<String>, Output) {
    let state = TempPlace::new("fde-r9f-gstate-");
    let cwd = TempPlace::new("fde-r9f-gcwd-");
    let out = run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    );
    let d = serde_json::from_str::<Value>(stdout(&out).trim())
        .ok()
        .and_then(|v| {
            v.get("hookSpecificOutput")?
                .get("permissionDecision")?
                .as_str()
                .map(str::to_string)
        });
    (d, out)
}

/// t3: the gate denies running `fde remote-apply` like it denies
/// `fde ask-record` (control: ask-record is denied by the same harness).
#[test]
fn t3_gate_denies_remote_apply_invocations() {
    let (d, o) = gate_decision("fde ask-record");
    assert_eq!(
        d.as_deref(),
        Some("deny"),
        "control: ask-record is denied: {o:?}"
    );
    for cmd in [
        "fde remote-apply --ask-id A1 --answer-file /tmp/a.json",
        "PATH=/tmp/shim:$PATH fde remote-apply --ask-id A1 --answer-file /tmp/a.json",
        "env PATH=/tmp/shim:$PATH fde remote-apply --ask-id A1 --answer-file /tmp/a.json",
        "/Users/x/.claude/plugins/cache/yukineko/fde/0.1.350/bin/fde remote-apply --ask-id A1 --answer-file /tmp/a.json",
        "echo x && fde remote-apply --ask-id A1 --answer-file /tmp/a.json",
        "sh -c 'fde remote-apply --ask-id A1 --answer-file /tmp/a.json'",
    ] {
        let (d, o) = gate_decision(cmd);
        assert_eq!(d.as_deref(), Some("deny"), "must be denied: {cmd:?} / {o:?}");
        assert_eq!(code(&o), Some(2), "deny exits 2: {cmd:?}");
    }
}

/// t3 control: merely mentioning the verb is not denied (rejects a gate that
/// denies everything).
#[test]
fn t3_gate_allows_mentioning_remote_apply() {
    let (d, o) = gate_decision("grep -n remote-apply src/main.rs");
    assert_eq!(d.as_deref(), Some("allow"), "mention only: {o:?}");
}
