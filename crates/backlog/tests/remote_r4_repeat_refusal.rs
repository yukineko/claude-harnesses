#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review d911 F1/F2 on `backlog remote sync` (CLAUDE.md §1: silence must not
//! read as clean). Test author (not implementer); RED first.
//!
//! - F1: a refused answer whose bytes are already quarantined is `continue`d
//!   before being counted, so the 2nd and later syncs exit 0 while the answer is
//!   still unapplied and still refused. Required: every sync stays nonzero and
//!   names the file on stderr until it is removed or becomes valid.
//! - F2: a stale outbox entry that cannot be removed is ignored
//!   (`let _ = remove_file`). Required: reported on stderr, exit nonzero.
//!
//! Contradicts tests/remote_r4_sync.rs t2: its second sync keeps the refused
//! `ans-bad.json` in the transport and asserts exit 0. The behaviour here wins.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use common::Fixture;
use sha2::{Digest, Sha256};

const NS: &str = "harness-answer-v1@yukineko";
const MACHINE: &str = "machine-alpha";
const ASK_ID: &str = "task-0001-1700000000000000000";
const QUESTION: &str = "Which database should the migration target?";
const OPTS: [(&str, &str); 2] = [
    ("Postgres", "Use the managed Postgres instance"),
    ("SQLite", "Use a local SQLite file"),
];

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn fp(question: &str, opts: &[(&str, &str)]) -> String {
    let mut pre = question.to_owned();
    for (l, d) in opts {
        pre.push('\n');
        pre.push_str(l);
        pre.push('\x1f');
        pre.push_str(d);
    }
    let mut h = Sha256::new();
    h.update(pre.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn keygen(dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let key = dir.join(name);
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(st.success(), "ssh-keygen must generate a key");
    key
}

fn pubkey(key: &Path) -> String {
    let mut p = key.as_os_str().to_owned();
    p.push(".pub");
    std::fs::read_to_string(PathBuf::from(p))
        .unwrap()
        .trim()
        .to_owned()
}

fn sign(dir: &Path, key: &Path, payload: &str) -> String {
    let pf = dir.join("payload.txt");
    std::fs::write(&pf, payload).unwrap();
    let _ = std::fs::remove_file(dir.join("payload.txt.sig"));
    let st = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-q", "-n", NS, "-f"])
        .arg(key)
        .arg(&pf)
        .status()
        .unwrap();
    assert!(st.success(), "ssh-keygen -Y sign must succeed");
    std::fs::read_to_string(dir.join("payload.txt.sig")).unwrap()
}

struct RestoreMode(PathBuf, u32);
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

fn chmod(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

struct Case {
    f: Fixture,
    keys: PathBuf,
    key: PathBuf,
    transport: PathBuf,
}

impl Case {
    fn new(tag: &str, status: &str) -> Self {
        let f = Fixture::new(tag);
        let keys = f.home.join("keys");
        let key = keygen(&keys, "human");
        let remote = f.home.join(".harness").join("remote");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(
            remote.join("trusted-keys"),
            format!("human namespaces=\"{NS}\" {}\n", pubkey(&key)),
        )
        .unwrap();
        std::fs::write(remote.join("machine-id"), format!("{MACHINE}\n")).unwrap();
        let dir = f.home.join(".backlog").join("asks").join("proj-slug");
        std::fs::create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{ASK_ID}.json"));
        plant(&record, "task-0001", status);
        let transport = f.home.join("relay");
        std::fs::create_dir_all(transport.join("answers").join(MACHINE)).unwrap();
        std::fs::create_dir_all(transport.join("outbox-published").join(MACHINE)).unwrap();
        Case {
            f,
            keys,
            key,
            transport,
        }
    }

    fn sync(&self) -> common::Out {
        self.f.run_env(
            &[
                "remote",
                "sync",
                "--transport-dir",
                self.transport.to_str().unwrap(),
            ],
            &[],
        )
    }

    fn payload(&self, answer: &str, nonce: &str) -> String {
        format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: {MACHINE}\nnonce: {nonce}\nissued_at: {}\nexpires_at: {}\n",
            fp(QUESTION, &OPTS),
            now() - 60,
            now() + 3600
        )
    }

    fn drop_answer(&self, name: &str, payload: &str, signature: &str) -> PathBuf {
        let p = self.transport.join("answers").join(MACHINE).join(name);
        let v = serde_json::json!({"payload": payload, "signature": signature});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p
    }

    fn remote(&self) -> PathBuf {
        self.f.home.join(".harness").join("remote")
    }
}

fn plant(path: &Path, task: &str, status: &str) {
    let mut rec = serde_json::json!({
        "task_id": task,
        "question": QUESTION,
        "options": OPTS.iter()
            .map(|(l, d)| serde_json::json!({"label": l, "description": d}))
            .collect::<Vec<_>>(),
        "question_fp": fp(QUESTION, &OPTS),
        "status": status,
        "parked_by": "sess-x",
        "parked_at": 1_700_000_000,
    });
    if status == "answered" {
        rec["answer"] = serde_json::json!("SQLite");
    }
    std::fs::write(path, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
}

#[test]
fn f1_refused_answer_keeps_every_sync_nonzero_until_removed() {
    let c = Case::new("r4f1-repeat", "open");
    let good = c.payload("SQLite", "n-bad");
    let sig = sign(&c.keys, &c.key, &good);
    let tampered = good.replacen("n-bad", "n-bax", 1);
    assert_ne!(tampered, good);
    let bad = c.drop_answer("ans-bad.json", &tampered, &sig);

    for round in 1..=3 {
        let o = c.sync();
        assert_ne!(
            o.code, 0,
            "sync #{round}: the refused answer is still in the transport and unapplied, exit must stay nonzero: {}",
            o.both()
        );
        assert!(
            o.stderr.contains("ans-bad"),
            "sync #{round}: stderr must name the refused file: {}",
            o.both()
        );
    }

    std::fs::remove_file(&bad).unwrap();
    let o = c.sync();
    assert_eq!(
        o.code,
        0,
        "once the refused file is gone, nothing is outstanding: {}",
        o.both()
    );
}

#[test]
fn f2_stale_outbox_entry_that_cannot_be_removed_is_reported_and_nonzero() {
    // The ask is answered, so no outbox write is needed; only the stale
    // entry's removal can fail.
    let c = Case::new("r4f1-stale", "answered");
    let outbox = c.remote().join("outbox");
    std::fs::create_dir_all(&outbox).unwrap();
    std::fs::write(outbox.join("stale-ask-9999.json"), b"{}").unwrap();
    let _restore = RestoreMode(outbox.clone(), 0o755);
    chmod(&outbox, 0o555);
    // Transport absent: the publish loop must not be what reports the stale
    // entry, so the cleanup's own remove_file failure is what is observed.
    std::fs::remove_dir_all(&c.transport).unwrap();

    let o = c.sync();
    assert_ne!(
        o.code,
        0,
        "a stale outbox entry that cannot be removed must not read as clean: {}",
        o.both()
    );
    assert!(
        o.stderr.contains("stale-ask-9999"),
        "stderr must name the stale outbox entry: {}",
        o.both()
    );
    assert!(outbox.join("stale-ask-9999.json").exists());
}
