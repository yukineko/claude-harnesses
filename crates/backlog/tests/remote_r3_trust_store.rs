#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R3 (§4.1 trust root, D1 two key kinds,
//! §7 T3/T6, §9 R3, §10 fail-closed 4): the local trust store is managed by
//! `backlog remote enroll|revoke|list`, and `backlog ask apply-signed` (R1/R2)
//! consults it.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first. The
//! R1/R2 contract (apply-signed, answer file, payload, ask record layout) is
//! reused; helpers are copied from tests/remote_r2_replay.rs.
//!
//! CLI under test (chosen by the test author; D candidates, see commit body):
//!
//! ```text
//! backlog remote enroll --kind answer|machine --key-file <PUB> \
//!     --fingerprint SHA256:<b64> [--storage presence-required]
//! backlog remote revoke --fingerprint SHA256:<b64>
//! backlog remote list
//! ```
//!
//! - Files (all under `$HOME/.harness/remote/`): `trusted-keys`
//!   (allowed_signers; an answer key is usable only under namespace
//!   `harness-answer-v1@yukineko`, a machine key only under a different
//!   namespace, so a machine key can never verify an answer: D1 kind
//!   separation) and `revoked-keys` (revocation list: one fingerprint per
//!   line; revocation is permanent tombstoning, enroll of a revoked
//!   fingerprint is refused). An absent `revoked-keys` means "nothing
//!   revoked"; one that exists but cannot be read means apply-signed refuses.
//!   Line formats are NOT pinned except what each test states.
//! - `--fingerprint` is mandatory and compared with `ssh-keygen -lf` of the
//!   key file; mismatch -> exit != 0, message mentions "fingerprint", and the
//!   store (both files) is byte-identical / still absent.
//! - Answer-key storage confirmation (spec 4.1/T3 + 10.4: "can't confirm ->
//!   don't enroll"; D2 says the machine cannot observe FIDO2 presence): the
//!   CLI cannot measure how a key is stored, so the enrolling human attests
//!   with `--storage presence-required`. An answer enroll without it, or with
//!   any other value, is refused (message mentions "storage"). Machine keys
//!   need no attestation (they live on the machine disk by design).
//! - `list` prints one line per active key containing its fingerprint and its
//!   kind word (`answer` / `machine`), exit 0.
//! - `revoke` removes the key from usable state: a signed-but-unapplied answer
//!   is refused afterwards (message mentions "revoked"), even if a stale
//!   copy of the key line is put back into trusted-keys.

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

fn pub_path(key: &Path) -> PathBuf {
    let mut p = key.as_os_str().to_owned();
    p.push(".pub");
    PathBuf::from(p)
}

/// `SHA256:...` as printed by `ssh-keygen -lf`.
fn fingerprint(key: &Path) -> String {
    let out = Command::new("ssh-keygen")
        .arg("-lf")
        .arg(pub_path(key))
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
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

struct Case {
    f: Fixture,
    keys: PathBuf,
    record: PathBuf,
}

impl Case {
    /// An open ask and a machine id, but NO trusted keys: the store is
    /// populated only through the CLI under test.
    fn new(tag: &str) -> Self {
        let f = Fixture::new(tag);
        let keys = f.home.join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        let remote = f.home.join(".harness").join("remote");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(remote.join("machine-id"), format!("{MACHINE}\n")).unwrap();
        let dir = f.home.join(".backlog").join("asks").join("proj-slug");
        std::fs::create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{ASK_ID}.json"));
        let rec = serde_json::json!({
            "task": ASK_ID,
            "question": QUESTION,
            "options": OPTS.iter()
                .map(|(l, d)| serde_json::json!({"label": l, "description": d}))
                .collect::<Vec<_>>(),
            "question_fp": fp(QUESTION, &OPTS),
            "status": "open",
            "parked_by": "sess-x",
            "parked_at": 1_700_000_000,
        });
        std::fs::write(&record, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
        Case { f, keys, record }
    }

    fn remote_dir(&self) -> PathBuf {
        self.f.home.join(".harness").join("remote")
    }

    fn trusted(&self) -> PathBuf {
        self.remote_dir().join("trusted-keys")
    }

    fn revoked(&self) -> PathBuf {
        self.remote_dir().join("revoked-keys")
    }

    /// Snapshot of a store file: `None` when absent.
    fn snap(p: &Path) -> Option<Vec<u8>> {
        std::fs::read(p).ok()
    }

    fn enroll_answer(&self, key: &Path) -> common::Out {
        let k = pub_path(key);
        let fpr = fingerprint(key);
        self.f.run(&[
            "remote",
            "enroll",
            "--kind",
            "answer",
            "--key-file",
            k.to_str().unwrap(),
            "--fingerprint",
            &fpr,
            "--storage",
            "presence-required",
        ])
    }

    fn enroll_machine(&self, key: &Path) -> common::Out {
        let k = pub_path(key);
        let fpr = fingerprint(key);
        self.f.run(&[
            "remote",
            "enroll",
            "--kind",
            "machine",
            "--key-file",
            k.to_str().unwrap(),
            "--fingerprint",
            &fpr,
        ])
    }

    fn payload(&self, nonce: &str) -> String {
        format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: Postgres\n\
             target-machine: {MACHINE}\nnonce: {nonce}\nissued_at: {}\nexpires_at: {}\n",
            fp(QUESTION, &OPTS),
            now() - 60,
            now() + 3600
        )
    }

    fn signed_file(&self, key: &Path, name: &str, payload: &str) -> String {
        let sig = sign(&self.keys, key, payload);
        let p = self.f.home.join(name);
        let v = serde_json::json!({"payload": payload, "signature": sig});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn apply(&self, file: &str) -> common::Out {
        self.f.run(&["ask", "apply-signed", "--answer-file", file])
    }

    fn record_bytes(&self) -> Vec<u8> {
        std::fs::read(&self.record).unwrap()
    }
}

fn assert_refused_mentions(o: &common::Out, needle: &str) {
    assert_ne!(o.code, 0, "must be refused: {}", o.both());
    assert!(
        o.both().to_lowercase().contains(needle),
        "refusal must mention {needle:?}: {}",
        o.both()
    );
}

// ------------------------------------------------- (1) enroll, fingerprint

#[test]
fn enroll_with_matching_fingerprint_is_listed_and_usable_by_apply_signed() {
    let c = Case::new("r3-enroll-ok");
    let key = keygen(&c.keys, "human");
    let o = c.enroll_answer(&key);
    assert_eq!(o.code, 0, "enroll must succeed: {}", o.both());

    let l = c.f.run(&["remote", "list"]);
    assert_eq!(l.code, 0, "list must succeed: {}", l.both());
    let line = l
        .stdout
        .lines()
        .find(|ln| ln.contains(&fingerprint(&key)))
        .unwrap_or_else(|| panic!("list must show the fingerprint: {}", l.both()));
    assert!(line.contains("answer"), "list line shows the kind: {line}");

    let file = c.signed_file(&key, "answer.json", &c.payload("n-enroll-ok"));
    let a = c.apply(&file);
    assert_eq!(
        a.code,
        0,
        "enrolled answer key must be usable: {}",
        a.both()
    );
    let rec: serde_json::Value = serde_json::from_slice(&c.record_bytes()).unwrap();
    assert_eq!(rec["status"], "answered");
    assert_eq!(rec["answer"], "Postgres");
}

#[test]
fn enroll_with_mismatched_fingerprint_is_refused_and_store_untouched() {
    let c = Case::new("r3-enroll-mismatch");
    let good = keygen(&c.keys, "good");
    let o = c.enroll_answer(&good);
    assert_eq!(o.code, 0, "setup enroll must succeed: {}", o.both());
    let trusted_before = Case::snap(&c.trusted());
    let revoked_before = Case::snap(&c.revoked());
    assert!(trusted_before.is_some(), "setup: trusted-keys must exist");

    let other = keygen(&c.keys, "other");
    let wrong = fingerprint(&good); // fingerprint of a DIFFERENT key
    let k = pub_path(&other);
    let r = c.f.run(&[
        "remote",
        "enroll",
        "--kind",
        "answer",
        "--key-file",
        k.to_str().unwrap(),
        "--fingerprint",
        &wrong,
        "--storage",
        "presence-required",
    ]);
    assert_refused_mentions(&r, "fingerprint");
    assert_eq!(
        Case::snap(&c.trusted()),
        trusted_before,
        "trusted-keys changed"
    );
    assert_eq!(
        Case::snap(&c.revoked()),
        revoked_before,
        "revoked-keys changed"
    );

    // the refused key must not be usable
    let file = c.signed_file(&other, "answer.json", &c.payload("n-mismatch"));
    let before = c.record_bytes();
    let a = c.apply(&file);
    assert_ne!(a.code, 0, "unenrolled key must not apply: {}", a.both());
    assert_eq!(c.record_bytes(), before);
}

#[test]
fn enroll_without_fingerprint_argument_is_refused() {
    let c = Case::new("r3-enroll-nofp");
    let key = keygen(&c.keys, "human");
    let k = pub_path(&key);
    let r = c.f.run(&[
        "remote",
        "enroll",
        "--kind",
        "answer",
        "--key-file",
        k.to_str().unwrap(),
        "--storage",
        "presence-required",
    ]);
    assert_ne!(r.code, 0, "no --fingerprint -> refuse: {}", r.both());
    assert!(
        Case::snap(&c.trusted()).is_none(),
        "nothing may be enrolled without a fingerprint"
    );
    // not vacuous: the same enroll with the fingerprint works
    assert_eq!(c.enroll_answer(&key).code, 0, "valid enroll must succeed");
}

#[test]
fn enroll_with_malformed_fingerprint_is_refused() {
    let c = Case::new("r3-enroll-badfp");
    let key = keygen(&c.keys, "human");
    let k = pub_path(&key);
    let r = c.f.run(&[
        "remote",
        "enroll",
        "--kind",
        "answer",
        "--key-file",
        k.to_str().unwrap(),
        "--fingerprint",
        "not-a-fingerprint",
        "--storage",
        "presence-required",
    ]);
    assert_refused_mentions(&r, "fingerprint");
    assert!(Case::snap(&c.trusted()).is_none());
}

// ------------------------------------------- (2) answer-key storage (T3)

#[test]
fn answer_key_enroll_without_storage_attestation_is_refused() {
    let c = Case::new("r3-no-storage");
    let key = keygen(&c.keys, "human");
    let k = pub_path(&key);
    let fpr = fingerprint(&key);
    let r = c.f.run(&[
        "remote",
        "enroll",
        "--kind",
        "answer",
        "--key-file",
        k.to_str().unwrap(),
        "--fingerprint",
        &fpr,
    ]);
    assert_refused_mentions(&r, "storage");
    assert!(
        Case::snap(&c.trusted()).is_none(),
        "unconfirmed storage -> nothing enrolled"
    );
    let file = c.signed_file(&key, "answer.json", &c.payload("n-no-storage"));
    let a = c.apply(&file);
    assert_ne!(a.code, 0, "must not be usable: {}", a.both());
}

#[test]
fn answer_key_enroll_with_non_presence_storage_is_refused() {
    let c = Case::new("r3-plain-storage");
    let key = keygen(&c.keys, "human");
    let k = pub_path(&key);
    let fpr = fingerprint(&key);
    let r = c.f.run(&[
        "remote",
        "enroll",
        "--kind",
        "answer",
        "--key-file",
        k.to_str().unwrap(),
        "--fingerprint",
        &fpr,
        "--storage",
        "plaintext-disk",
    ]);
    assert_refused_mentions(&r, "storage");
    assert!(Case::snap(&c.trusted()).is_none());
}

// -------------------------------------------------------- (3) revocation

#[test]
fn revoke_refuses_a_signed_but_not_yet_applied_answer() {
    let c = Case::new("r3-revoke");
    let key = keygen(&c.keys, "human");
    assert_eq!(c.enroll_answer(&key).code, 0);
    // signed while the key is still trusted, but not applied
    let file = c.signed_file(&key, "answer.json", &c.payload("n-revoke"));

    let r =
        c.f.run(&["remote", "revoke", "--fingerprint", &fingerprint(&key)]);
    assert_eq!(r.code, 0, "revoke must succeed: {}", r.both());

    let before = c.record_bytes();
    let a = c.apply(&file);
    assert_refused_mentions(&a, "revoked");
    assert_eq!(c.record_bytes(), before, "record must be byte-identical");
}

#[test]
fn revocation_list_wins_over_a_stale_trusted_keys_copy() {
    let c = Case::new("r3-revoke-stale");
    let key = keygen(&c.keys, "human");
    assert_eq!(c.enroll_answer(&key).code, 0);
    let stale = Case::snap(&c.trusted()).unwrap();
    let file = c.signed_file(&key, "answer.json", &c.payload("n-stale"));
    let r =
        c.f.run(&["remote", "revoke", "--fingerprint", &fingerprint(&key)]);
    assert_eq!(r.code, 0, "revoke must succeed: {}", r.both());
    // an old copy of trusted-keys comes back (backup restore, rsync, ...)
    std::fs::write(c.trusted(), stale).unwrap();

    let before = c.record_bytes();
    let a = c.apply(&file);
    assert_refused_mentions(&a, "revoked");
    assert_eq!(c.record_bytes(), before);
}

#[test]
fn revoked_fingerprint_cannot_be_enrolled_again() {
    let c = Case::new("r3-reenroll");
    let key = keygen(&c.keys, "human");
    assert_eq!(c.enroll_answer(&key).code, 0);
    let r =
        c.f.run(&["remote", "revoke", "--fingerprint", &fingerprint(&key)]);
    assert_eq!(r.code, 0, "revoke must succeed: {}", r.both());
    let trusted = Case::snap(&c.trusted());
    let revoked = Case::snap(&c.revoked());
    let again = c.enroll_answer(&key);
    assert_refused_mentions(&again, "revoked");
    assert_eq!(Case::snap(&c.trusted()), trusted);
    assert_eq!(Case::snap(&c.revoked()), revoked);
}

#[test]
fn revoke_with_malformed_fingerprint_is_refused_and_list_untouched() {
    let c = Case::new("r3-revoke-bad");
    let key = keygen(&c.keys, "human");
    assert_eq!(c.enroll_answer(&key).code, 0);
    let trusted = Case::snap(&c.trusted());
    let revoked = Case::snap(&c.revoked());
    let r = c.f.run(&["remote", "revoke", "--fingerprint", "garbage"]);
    assert_refused_mentions(&r, "fingerprint");
    assert_eq!(Case::snap(&c.trusted()), trusted);
    assert_eq!(Case::snap(&c.revoked()), revoked);
}

#[test]
fn unreadable_revocation_list_makes_apply_signed_refuse() {
    let c = Case::new("r3-revlist-unreadable");
    let key = keygen(&c.keys, "human");
    assert_eq!(c.enroll_answer(&key).code, 0);
    let file = c.signed_file(&key, "answer.json", &c.payload("n-unreadable"));
    // exists but cannot be read as a file: a directory
    std::fs::create_dir_all(c.revoked()).unwrap();

    let before = c.record_bytes();
    let a = c.apply(&file);
    assert_ne!(
        a.code,
        0,
        "unreadable revocation list -> refuse: {}",
        a.both()
    );
    assert_eq!(c.record_bytes(), before, "record must be byte-identical");
}

#[test]
fn absent_revocation_list_means_nothing_revoked() {
    // Over-strictness guard: a fresh store has no revoked-keys file.
    let c = Case::new("r3-revlist-absent");
    let key = keygen(&c.keys, "human");
    assert_eq!(c.enroll_answer(&key).code, 0);
    let _ = std::fs::remove_file(c.revoked());
    assert!(!c.revoked().exists());
    let file = c.signed_file(&key, "answer.json", &c.payload("n-absent"));
    let a = c.apply(&file);
    assert_eq!(a.code, 0, "absent list is not a failure: {}", a.both());
}

// ---------------------------------------------------- (4) kind separation

#[test]
fn machine_key_cannot_sign_answers() {
    let c = Case::new("r3-machine-kind");
    let machine = keygen(&c.keys, "machine");
    let o = c.enroll_machine(&machine);
    assert_eq!(
        o.code,
        0,
        "machine enroll needs no attestation: {}",
        o.both()
    );
    let l = c.f.run(&["remote", "list"]);
    let line = l
        .stdout
        .lines()
        .find(|ln| ln.contains(&fingerprint(&machine)))
        .unwrap_or_else(|| panic!("list must show the machine key: {}", l.both()));
    assert!(line.contains("machine"), "kind shown: {line}");

    // a model on the machine signs a self-answer with the machine key
    let file = c.signed_file(&machine, "answer.json", &c.payload("n-machine"));
    let before = c.record_bytes();
    let a = c.apply(&file);
    assert_ne!(
        a.code,
        0,
        "machine key must not verify an answer: {}",
        a.both()
    );
    assert_eq!(c.record_bytes(), before, "record must be byte-identical");
}

#[test]
fn invalid_kind_is_refused() {
    let c = Case::new("r3-bad-kind");
    let key = keygen(&c.keys, "human");
    let k = pub_path(&key);
    let fpr = fingerprint(&key);
    let r = c.f.run(&[
        "remote",
        "enroll",
        "--kind",
        "root",
        "--key-file",
        k.to_str().unwrap(),
        "--fingerprint",
        &fpr,
        "--storage",
        "presence-required",
    ]);
    assert_ne!(r.code, 0, "unknown kind must be refused: {}", r.both());
    assert!(Case::snap(&c.trusted()).is_none());
    // not vacuous: a known kind with the same arguments works
    assert_eq!(c.enroll_answer(&key).code, 0, "valid kind must enroll");
}

// --------------------------------------------- (5) unwritable store

#[test]
fn enroll_into_an_unwritable_store_is_refused() {
    let c = Case::new("r3-store-dir");
    let key = keygen(&c.keys, "human");
    // trusted-keys is a directory: the store cannot be updated
    std::fs::create_dir_all(c.trusted()).unwrap();
    let o = c.enroll_answer(&key);
    assert_ne!(o.code, 0, "unwritable store -> refuse: {}", o.both());
    // not vacuous: the same enroll works once the store is writable
    std::fs::remove_dir_all(c.trusted()).unwrap();
    let ok = c.enroll_answer(&key);
    assert_eq!(
        ok.code,
        0,
        "enroll must work on a sane store: {}",
        ok.both()
    );
}
