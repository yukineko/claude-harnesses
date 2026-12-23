#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R2 (§4.3 items 5-6, §9 R2, §8 D8/D10, T9/T11):
//! replay, the nonce store and concurrent apply of `backlog ask apply-signed`.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first. The
//! CLI, answer-file format, payload, key layout and ask-record layout are the
//! R1 contract (tests/remote_r1_apply_signed.rs on branch red-r1); the helpers
//! below are copied from it with a controllable nonce.
//!
//! R2 choices made by the test author (spec leaves them open; D candidates):
//!
//! - Nonce store: the file `$HOME/.harness/remote/nonces` (UTF-8 text). The
//!   test never pins its line format, only: unreadable / a directory /
//!   non-UTF-8 garbage / unwritable -> apply-signed refuses (exit != 0), the
//!   record is byte-identical and the message mentions "nonce" (spec 4.3-5:
//!   "使用済み nonce の記録が読めない → 受理しない"; R2 done: "読めない・書けない
//!   なら適用しない"). Each such test then repairs the store and applies the
//!   SAME file successfully, so the refusal is proven to be about the store
//!   and not about some other defect in the answer.
//! - Replay (same answer file applied twice): the second run is a no-op with
//!   exit 0 (spec R2 allows "非 0 でなくてよい"), the record is byte-identical
//!   to the post-first-apply bytes, and stdout+stderr contain "replay".
//! - A nonce reused for a DIFFERENT ask (valid otherwise): refused (exit != 0),
//!   that ask's record byte-identical, message mentions "nonce".
//! - Ask already `answered` by the local hook path, then a signed answer: exit
//!   != 0 (same as R1 already_answered_ask_is_refused), record byte-identical,
//!   the earlier answer kept, message mentions "answered".
//! - Concurrent apply of two valid answers (different labels, different
//!   nonces) for the same open ask: exactly one exits 0, the other exits != 0,
//!   the record is valid JSON, `status:"answered"` and its `answer` is the
//!   label of the process that exited 0 (several rounds).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use common::Fixture;
use sha2::{Digest, Sha256};

const NS: &str = "harness-answer-v1@yukineko";
const MACHINE: &str = "machine-alpha";
const ASK_ID: &str = "task-0001-1700000000000000000";
const OTHER_ASK_ID: &str = "task-0002-1700000000000000001";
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

/// `ssh-keygen -Y sign` over `payload`; returns the armored signature.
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
    key: PathBuf,
    record: PathBuf,
}

fn open_record(ask_id: &str) -> serde_json::Value {
    serde_json::json!({
        "task": ask_id,
        "question": QUESTION,
        "options": OPTS.iter()
            .map(|(l, d)| serde_json::json!({"label": l, "description": d}))
            .collect::<Vec<_>>(),
        "question_fp": fp(QUESTION, &OPTS),
        "status": "open",
        "parked_by": "sess-x",
        "parked_at": 1_700_000_000,
    })
}

impl Case {
    /// An open ask, a trusted key, a machine id — everything valid.
    fn new(tag: &str) -> Self {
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
        std::fs::write(
            &record,
            serde_json::to_vec_pretty(&open_record(ASK_ID)).unwrap(),
        )
        .unwrap();
        Case {
            f,
            keys,
            key,
            record,
        }
    }

    /// A second open ask (same question/options) in the same slug dir.
    fn second_ask(&self) -> PathBuf {
        let p = self
            .record
            .parent()
            .unwrap()
            .join(format!("{OTHER_ASK_ID}.json"));
        std::fs::write(
            &p,
            serde_json::to_vec_pretty(&open_record(OTHER_ASK_ID)).unwrap(),
        )
        .unwrap();
        p
    }

    fn remote_dir(&self) -> PathBuf {
        self.f.home.join(".harness").join("remote")
    }

    /// The nonce store path chosen by this test file (see module doc).
    fn nonce_store(&self) -> PathBuf {
        self.remote_dir().join("nonces")
    }

    fn payload(&self, ask_id: &str, answer: &str, nonce: &str) -> String {
        format!(
            "answer-v1\nask-id: {ask_id}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: {MACHINE}\nnonce: {nonce}\nissued_at: {}\nexpires_at: {}\n",
            fp(QUESTION, &OPTS),
            now() - 60,
            now() + 3600
        )
    }

    /// Signed answer file at `<home>/<name>`.
    fn signed_file(&self, name: &str, payload: &str) -> String {
        let sig = sign(&self.keys, &self.key, payload);
        let p = self.f.home.join(name);
        let v = serde_json::json!({"payload": payload, "signature": sig});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn apply(&self, file: &str) -> common::Out {
        self.f
            .run_env(&["ask", "apply-signed", "--answer-file", file], &[])
    }

    fn bytes_of(p: &Path) -> Vec<u8> {
        std::fs::read(p).unwrap()
    }

    fn record_json(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&self.record).unwrap())
            .expect("the ask record must stay valid JSON")
    }
}

fn lc(o: &common::Out) -> String {
    o.both().to_lowercase()
}

/// A refusal of apply-signed that is not a clap usage error.
fn assert_real_refusal(o: &common::Out, needle: &str) {
    assert_ne!(o.code, 0, "must be refused (exit != 0): {}", o.both());
    let l = lc(o);
    assert!(
        !l.contains("unrecognized subcommand") && !l.contains("unexpected argument"),
        "must be a real refusal, not a usage error: {}",
        o.both()
    );
    assert!(
        l.contains(needle),
        "refusal must mention {needle:?}: {}",
        o.both()
    );
}

/// Restores permissions on drop so a failed assert cannot leave an
/// undeletable temp tree behind.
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

// ---------------------------------------------------------------- (1) replay

#[test]
fn same_answer_file_applied_twice_second_is_noop_replay() {
    let c = Case::new("r2-replay");
    let file = c.signed_file("answer.json", &c.payload(ASK_ID, "Postgres", "n-replay-1"));

    let first = c.apply(&file);
    assert_eq!(first.code, 0, "first apply must succeed: {}", first.both());
    assert_eq!(c.record_json()["status"], "answered");
    assert_eq!(c.record_json()["answer"], "Postgres");
    let after_first = Case::bytes_of(&c.record);

    let second = c.apply(&file);
    assert_eq!(
        second.code,
        0,
        "replay is a documented no-op with exit 0 (spec R2): {}",
        second.both()
    );
    assert!(
        lc(&second).contains("replay"),
        "replay must be reported as such on stdout/stderr: {}",
        second.both()
    );
    assert_eq!(
        Case::bytes_of(&c.record),
        after_first,
        "replay must leave the record byte-identical"
    );
}

// ------------------------------------------------- (2) nonce reused, other ask

#[test]
fn nonce_reused_for_a_different_ask_is_refused_record_unchanged() {
    let c = Case::new("r2-nonce-other-ask");
    let other = c.second_ask();

    let f1 = c.signed_file("a1.json", &c.payload(ASK_ID, "Postgres", "n-shared"));
    let o1 = c.apply(&f1);
    assert_eq!(o1.code, 0, "first apply must succeed: {}", o1.both());

    // Different ask, different file, validly signed, SAME nonce.
    let f2 = c.signed_file("a2.json", &c.payload(OTHER_ASK_ID, "SQLite", "n-shared"));
    let before = Case::bytes_of(&other);
    let o2 = c.apply(&f2);
    assert_real_refusal(&o2, "nonce");
    assert_eq!(
        Case::bytes_of(&other),
        before,
        "the other ask must stay open and byte-identical"
    );
    let v: serde_json::Value = serde_json::from_slice(&Case::bytes_of(&other)).unwrap();
    assert_eq!(v["status"], "open");
}

#[test]
fn control_fresh_nonce_for_the_other_ask_is_accepted() {
    // Guards test (2): the refusal above must come from the reused nonce, so
    // the same other-ask answer with a fresh nonce has to succeed.
    let c = Case::new("r2-nonce-control");
    let other = c.second_ask();
    let f1 = c.signed_file("a1.json", &c.payload(ASK_ID, "Postgres", "n-one"));
    assert_eq!(c.apply(&f1).code, 0);
    let f2 = c.signed_file("a2.json", &c.payload(OTHER_ASK_ID, "SQLite", "n-two"));
    let o2 = c.apply(&f2);
    assert_eq!(o2.code, 0, "fresh nonce must be accepted: {}", o2.both());
    let v: serde_json::Value = serde_json::from_slice(&Case::bytes_of(&other)).unwrap();
    assert_eq!(v["status"], "answered");
    assert_eq!(v["answer"], "SQLite");
}

// ------------------------------------------------------ (3) nonce store broken

/// Runs the broken-store scenario: `break_it` damages `<home>/.harness/remote/nonces`
/// (and may return a guard restoring modes), apply must refuse leaving the
/// record untouched; then `repair` fixes the store and the SAME file applies.
fn broken_store_case(
    tag: &str,
    break_it: impl FnOnce(&Case) -> Vec<RestoreMode>,
    repair: impl FnOnce(&Case),
) {
    let c = Case::new(tag);
    let file = c.signed_file("answer.json", &c.payload(ASK_ID, "Postgres", "n-store-1"));
    let guards = break_it(&c);
    let before = Case::bytes_of(&c.record);

    let o = c.apply(&file);
    assert_real_refusal(&o, "nonce");
    assert_eq!(
        Case::bytes_of(&c.record),
        before,
        "a broken nonce store must leave the record byte-identical (ask stays open)"
    );
    assert_eq!(c.record_json()["status"], "open");

    drop(guards);
    repair(&c);
    let ok = c.apply(&file);
    assert_eq!(
        ok.code, 0,
        "once the store is healthy the same file must apply (so the refusal was about the store): {}",
        ok.both()
    );
    assert_eq!(c.record_json()["status"], "answered");
}

#[test]
fn unreadable_nonce_store_refuses_and_leaves_record_open() {
    broken_store_case(
        "r2-store-unreadable",
        |c| {
            std::fs::write(c.nonce_store(), "").unwrap();
            chmod(&c.nonce_store(), 0o000);
            vec![RestoreMode(c.nonce_store(), 0o600)]
        },
        |c| chmod(&c.nonce_store(), 0o600),
    );
}

#[test]
fn nonce_store_that_is_a_directory_refuses() {
    broken_store_case(
        "r2-store-is-dir",
        |c| {
            std::fs::create_dir_all(c.nonce_store()).unwrap();
            vec![]
        },
        |c| std::fs::remove_dir_all(c.nonce_store()).unwrap(),
    );
}

#[test]
fn garbage_nonce_store_refuses() {
    broken_store_case(
        "r2-store-garbage",
        |c| {
            // Not UTF-8, so no line-based nonce list can be parsed from it.
            std::fs::write(
                c.nonce_store(),
                [0xffu8, 0xfe, 0x00, 0x80, 0xc3, 0x28, 0xff],
            )
            .unwrap();
            vec![]
        },
        |c| std::fs::remove_file(c.nonce_store()).unwrap(),
    );
}

#[test]
fn unwritable_nonce_store_refuses() {
    broken_store_case(
        "r2-store-unwritable",
        |c| {
            // Readable but neither the file nor its directory can be written:
            // the used nonce cannot be recorded, so the answer must not apply.
            std::fs::write(c.nonce_store(), "").unwrap();
            chmod(&c.nonce_store(), 0o444);
            chmod(&c.remote_dir(), 0o555);
            vec![
                RestoreMode(c.remote_dir(), 0o755),
                RestoreMode(c.nonce_store(), 0o644),
            ]
        },
        |c| {
            chmod(&c.remote_dir(), 0o755);
            chmod(&c.nonce_store(), 0o644);
        },
    );
}

// ----------------------------------------- (4) local hook answered it first

#[test]
fn signed_answer_after_local_hook_answer_is_refused_earlier_answer_kept() {
    let c = Case::new("r2-local-first");
    // The local PostToolUse hook path answered first.
    let mut v = c.record_json();
    v["status"] = "answered".into();
    v["answer"] = "SQLite".into();
    std::fs::write(&c.record, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let before = Case::bytes_of(&c.record);

    let file = c.signed_file("answer.json", &c.payload(ASK_ID, "Postgres", "n-late-1"));
    let o = c.apply(&file);
    assert_real_refusal(&o, "answered");
    assert_eq!(
        Case::bytes_of(&c.record),
        before,
        "the later signed answer must be a no-op: record byte-identical"
    );
    assert_eq!(c.record_json()["answer"], "SQLite", "earlier answer kept");
}

// ------------------------------------- (5) concurrent apply, same ask, 2 answers

#[test]
fn concurrent_apply_two_valid_answers_exactly_one_wins() {
    for round in 0..8 {
        let c = Case::new(&format!("r2-race-{round}"));
        let fa = c.signed_file("a.json", &c.payload(ASK_ID, "Postgres", "n-race-a"));
        let fb = c.signed_file("b.json", &c.payload(ASK_ID, "SQLite", "n-race-b"));

        let (oa, ob) = std::thread::scope(|s| {
            let ha = s.spawn(|| c.apply(&fa));
            let hb = s.spawn(|| c.apply(&fb));
            (ha.join().unwrap(), hb.join().unwrap())
        });

        let winners: Vec<(&str, &common::Out)> = [("Postgres", &oa), ("SQLite", &ob)]
            .into_iter()
            .filter(|(_, o)| o.code == 0)
            .collect();
        assert_eq!(
            winners.len(),
            1,
            "round {round}: exactly one apply may exit 0\nA: {}\nB: {}",
            oa.both(),
            ob.both()
        );
        let (won, _) = winners[0];
        let loser = if won == "Postgres" { &ob } else { &oa };
        assert_ne!(loser.code, 0, "round {round}: the loser must not exit 0");

        let v = c.record_json();
        assert_eq!(v["status"], "answered", "round {round}");
        assert_eq!(
            v["answer"], won,
            "round {round}: the record must carry the winner's answer, not a mix"
        );
    }
}
