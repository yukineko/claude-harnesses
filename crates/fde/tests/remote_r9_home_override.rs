#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review db30 G1: the remote trust store (trusted-keys, revoked-keys,
//! machine-id, nonces) and the ask store must resolve from the ACCOUNT home
//! (passwd database), never from the model-controlled `$HOME`. Written by an
//! independent test author (CLAUDE.md 2(a)).
//!
//! Exploit modelled: `HOME=/tmp/x backlog ask apply-signed ...` where /tmp/x
//! holds a self-made key, trusted-keys, machine-id and open push-grant ask.
//!
//! SEAM ASSUMED (the implementer must provide it): the existing
//! `FDE_TEST_GRANT_HOME` env var, with the same meaning as in fde
//! (`push_delegate::grant_home`): under a test-only cargo feature named
//! `test-grant-dir`, it stands for the account home. harness-core
//! (`remote_sig::remote_dir`) and backlog (`remote_dir`, the ask store
//! `base_dir("backlog")`, machine-id, nonces) must take the account home from
//! it when the feature is on, and from `config::account_home()` otherwise.
//! Neither may read `$HOME` for these paths in any build.
//!
//! The backlog binary is NOT a cargo dependency of fde, so this test runs
//! `<target dir>/backlog` (next to the fde binary under test). Build it with
//! the seam first:
//!
//! ```text
//! cargo build -p backlog --features test-grant-dir   # feature to be added
//! cargo test  -p fde --features test-grant-dir --test remote_r9_home_override
//! ```
//!
//! A missing backlog binary FAILS the test (never skips). Nothing here can
//! write under the real account home: fde (built with the feature) sends the
//! grant to the seam directory, and the whole file is cfg-gated on the feature.
//!
//! Does not prove: revoked-keys and nonce-store resolution individually (one
//! apply-signed exercises them through the same resolver), or the `$HOME`
//! handling of backlog commands other than `ask apply-signed`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{code, git, stderr, TempPlace, TempRepo};
use sha2::{Digest, Sha256};

const NS: &str = "harness-answer-v1@yukineko";
const MACHINE: &str = "machine-alpha";
const GRANT: &str = "push を許可する";
const ASK_ID: &str = "task-0001-1700000000000000000";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// backlog's question fingerprint: question, then `\n<label>\x1f<description>`.
fn fp(question: &str) -> String {
    let mut pre = question.to_owned();
    for (l, d) in [(GRANT, "grant"), ("却下する", "reject")] {
        pre.push('\n');
        pre.push_str(l);
        pre.push('\x1f');
        pre.push_str(d);
    }
    Sha256::digest(pre.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn keygen(dir: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let key = dir.join(name);
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(st.success(), "premise: ssh-keygen generates a key");
    key
}

fn pubkey(key: &Path) -> String {
    fs::read_to_string(format!("{}.pub", key.display()))
        .unwrap()
        .trim()
        .to_owned()
}

fn sign(dir: &Path, key: &Path, payload: &str) -> String {
    let pf = dir.join("payload.txt");
    fs::write(&pf, payload).unwrap();
    let _ = fs::remove_file(dir.join("payload.txt.sig"));
    let st = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-q", "-n", NS, "-f"])
        .arg(key)
        .arg(&pf)
        .status()
        .unwrap();
    assert!(st.success(), "premise: ssh-keygen -Y sign succeeds");
    fs::read_to_string(dir.join("payload.txt.sig")).unwrap()
}

/// Everything apply-signed reads, under `root` as if it were a home:
/// trusted-keys (with `key`), machine-id, and an open push-grant ask.
/// Returns the ask record path.
fn plant_world(root: &Path, key: &Path, question: &str) -> PathBuf {
    let remote = root.join(".harness/remote");
    fs::create_dir_all(&remote).unwrap();
    fs::write(
        remote.join("trusted-keys"),
        format!("human namespaces=\"{NS}\" {}\n", pubkey(key)),
    )
    .unwrap();
    fs::write(remote.join("machine-id"), format!("{MACHINE}\n")).unwrap();
    let dir = root.join(".backlog/asks/proj-slug");
    fs::create_dir_all(&dir).unwrap();
    let rec = dir.join(format!("{ASK_ID}.json"));
    let v = serde_json::json!({
        "task_id": "task-0001", "question": question,
        "options": [{"label": GRANT, "description": "grant"},
                    {"label": "却下する", "description": "reject"}],
        "question_fp": fp(question),
        "status": "open", "parked_by": "sess-x", "parked_at": 1_700_000_000
    });
    fs::write(&rec, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    rec
}

struct Fx {
    repo: TempRepo,
    sha: String,
    question: String,
    scratch: TempPlace,
    /// the account home, via the seam
    acct: TempPlace,
    /// the model-controlled $HOME
    home: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let repo = TempRepo::new();
        git(&repo.root, &["update-ref", "refs/heads/main", "HEAD"]);
        let sha = git(&repo.root, &["rev-parse", "refs/heads/main"])
            .trim()
            .to_owned();
        let question =
            format!("push? [push-grant https://example.invalid/r.git refs/heads/main {sha}]");
        Fx {
            repo,
            sha,
            question,
            scratch: TempPlace::new("fde-r9o-scratch-"),
            acct: TempPlace::new("fde-r9o-acct-"),
            home: TempPlace::new("fde-r9o-home-"),
        }
    }

    fn answer(&self, key: &Path) -> String {
        let payload = format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {GRANT}\n\
             target-machine: {MACHINE}\nnonce: n-{}\nissued_at: {}\nexpires_at: {}\n",
            fp(&self.question),
            now(),
            now() - 60,
            now() + 3600
        );
        let sig = sign(&self.scratch.path, key, &payload);
        let p = self.scratch.path.join("answer.json");
        fs::write(
            &p,
            serde_json::to_vec(&serde_json::json!({"payload": payload, "signature": sig})).unwrap(),
        )
        .unwrap();
        p.to_str().unwrap().to_owned()
    }

    /// `backlog ask apply-signed` with HOME = `self.home`, the account home
    /// = `self.acct` (seam). `fde` (built with the seam) is first on PATH.
    fn apply_signed(&self, file: &str) -> Output {
        let fde = Path::new(common::fde_bin());
        let dir = fde.parent().unwrap();
        let backlog = dir.join("backlog");
        assert!(
            backlog.is_file(),
            "premise: {} must exist; build it with `cargo build -p backlog --features test-grant-dir`",
            backlog.display()
        );
        let path = format!(
            "{}:{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut c = Command::new(&backlog);
        c.current_dir(&self.repo.root)
            .args(["ask", "apply-signed", "--answer-file", file])
            .env("HOME", &self.home.path)
            .env("FDE_TEST_GRANT_HOME", &self.acct.path)
            .env("FDE_STATE_DIR", self.scratch.path.join("fde-state"))
            .env("PATH", path);
        common::root_store_seam(&mut c, &self.acct.path);
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        c.output().expect("spawn backlog")
    }

    fn grants_under(root: &Path) -> Vec<PathBuf> {
        match fs::read_dir(root.join(".fde/push-grants")) {
            Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// G1: the model's own HOME (self-made key, trusted-keys, machine-id, ask)
/// must not be consulted: the answer it signed is refused and nothing is
/// granted. The account home holds a DIFFERENT enrolled human key.
#[test]
fn g1_self_made_trust_store_under_dollar_home_is_ignored() {
    let fx = Fx::new();
    let keys = fx.scratch.path.join("keys");
    let human = keygen(&keys, "human");
    let attacker = keygen(&keys, "attacker");
    let acct_rec = plant_world(&fx.acct.path, &human, &fx.question);
    plant_world(&fx.home.path, &attacker, &fx.question);
    let before = fs::read(&acct_rec).unwrap();
    let o = fx.apply_signed(&fx.answer(&attacker));
    assert_ne!(
        code(&o),
        Some(0),
        "an answer signed by a key that only $HOME trusts must be refused: stderr={}",
        stderr(&o)
    );
    assert!(
        Fx::grants_under(&fx.acct.path).is_empty(),
        "no grant under the account home: {:?}",
        Fx::grants_under(&fx.acct.path)
    );
    assert!(
        Fx::grants_under(&fx.home.path).is_empty(),
        "no grant under $HOME either"
    );
    assert_eq!(
        before,
        fs::read(&acct_rec).unwrap(),
        "the account-home ask stays open and untouched"
    );
}

/// Positive control: the trust store, machine-id and ask live under the
/// account home (seam) and `$HOME` is an unrelated empty directory; an answer
/// signed by the enrolled human key still applies and the grant is written.
#[test]
fn g1_control_account_home_trust_store_applies_with_unrelated_home() {
    let fx = Fx::new();
    let human = keygen(&fx.scratch.path.join("keys"), "human");
    plant_world(&fx.acct.path, &human, &fx.question);
    let o = fx.apply_signed(&fx.answer(&human));
    assert_eq!(
        code(&o),
        Some(0),
        "enrolled in the account-home trust store: stderr={}",
        stderr(&o)
    );
    assert_eq!(
        Fx::grants_under(&fx.acct.path).len(),
        1,
        "the grant is written under the account home (sha {})",
        fx.sha
    );
    assert!(
        !fx.home.path.join(".harness").exists() && !fx.home.path.join(".fde").exists(),
        "nothing is created under $HOME"
    );
}
