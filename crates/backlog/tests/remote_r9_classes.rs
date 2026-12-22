#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md §13 (R9): other human-Ask classes ride the
//! signed-answer path. backlog side of the seam. Written by an independent test
//! author (CLAUDE.md 2(a)), RED first. The fde side is
//! `crates/fde/tests/remote_r9_classes.rs`.
//!
//! Contract pinned down here (`backlog ask apply-signed --answer-file F`, as in R1):
//!
//! - An ask whose stored `question` carries a class marker (`[fde-ratify ...]`
//!   or `[push-grant ...]`) is a CLASS ask. After backlog's own verification
//!   (unchanged: R1 checks 1-6), and BEFORE marking the ask answered, apply-signed
//!   runs `fde remote-apply --ask-id <ID> --answer-file <F>` (`fde` from PATH;
//!   here a shim that logs its argv). Exit 0 -> the ask becomes `answered`
//!   (as today). Non-zero, or `fde` unspawnable -> apply-signed exits non-zero
//!   and the ask record is byte-identical (still `open`; the human can re-answer).
//! - Verification failure (tampered / unsigned / expired) -> `fde` is NOT run.
//! - A non-class ask never runs `fde`.
//! - `backlog ask verify-signed --answer-file F` (the read-only half fde calls):
//!   the same checks as apply-signed, writes nothing (record and nonce store
//!   byte-identical), exit status is the verdict.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use common::Fixture;
use sha2::{Digest, Sha256};

const NS: &str = "harness-answer-v1@yukineko";
const MACHINE: &str = "machine-alpha";
const ASK_ID: &str = "task-0001-1700000000000000000";
const OPTS: [(&str, &str); 2] = [("批准する", "approve"), ("却下する", "reject")];

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn fp(question: &str) -> String {
    let mut pre = question.to_owned();
    for (l, d) in OPTS {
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
    std::fs::create_dir_all(dir).unwrap();
    let key = dir.join(name);
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(st.success());
    key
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
    assert!(st.success());
    std::fs::read_to_string(dir.join("payload.txt.sig")).unwrap()
}

struct Case {
    f: Fixture,
    keys: PathBuf,
    key: PathBuf,
    record: PathBuf,
    question: String,
    log: PathBuf,
}

impl Case {
    fn new(tag: &str, question: &str, fde_exit: i32) -> Self {
        let f = Fixture::new(tag);
        let keys = f.home.join("keys");
        let key = keygen(&keys, "human");
        let pubkey = std::fs::read_to_string(format!("{}.pub", key.display())).unwrap();
        let remote = f.home.join(".harness").join("remote");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(
            remote.join("trusted-keys"),
            format!("human namespaces=\"{NS}\" {}\n", pubkey.trim()),
        )
        .unwrap();
        std::fs::write(remote.join("machine-id"), format!("{MACHINE}\n")).unwrap();
        let dir = f.home.join(".backlog").join("asks").join("proj-slug");
        std::fs::create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{ASK_ID}.json"));
        let rec = serde_json::json!({
            "task_id": "task-0001", "question": question,
            "options": OPTS.iter()
                .map(|(l, d)| serde_json::json!({"label": l, "description": d}))
                .collect::<Vec<_>>(),
            "question_fp": fp(question), "status": "open",
            "parked_by": "sess-x", "parked_at": 1_700_000_000,
        });
        std::fs::write(&record, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
        let log = f.home.join("fde-calls.log");
        f.write_exec_shim(
            "fde",
            &format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit {fde_exit}\n",
                log.display()
            ),
        );
        Case {
            f,
            keys,
            key,
            record,
            question: question.to_owned(),
            log,
        }
    }

    fn payload(&self, answer: &str, expires: i64) -> String {
        format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: {MACHINE}\nnonce: n-{}\nissued_at: {}\nexpires_at: {expires}\n",
            fp(&self.question),
            now(),
            now() - 60
        )
    }

    fn file(&self, payload: &str, sig: &str) -> String {
        let p = self.f.home.join("answer.json");
        let v = serde_json::json!({"payload": payload, "signature": sig});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn good(&self) -> String {
        let pl = self.payload("批准する", now() + 3600);
        let sig = sign(&self.keys, &self.key, &pl);
        self.file(&pl, &sig)
    }

    fn apply(&self, file: &str) -> common::Out {
        self.f
            .run_env(&["ask", "apply-signed", "--answer-file", file], &[])
    }

    fn verify(&self, file: &str) -> common::Out {
        self.f
            .run_env(&["ask", "verify-signed", "--answer-file", file], &[])
    }

    fn rec(&self) -> Vec<u8> {
        std::fs::read(&self.record).unwrap()
    }

    fn fde_calls(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

const RATIFY_Q: &str = "R1 を批准しますか? [fde-ratify aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb R1]";
const GRANT_Q: &str = "push してよいですか? [push-grant https://example.invalid/r.git refs/heads/main cccccccccccccccccccccccccccccccccccccccc]";

fn assert_real_refusal(o: &common::Out, why: &str) {
    assert_ne!(o.code, 0, "{why}: {}", o.both());
    assert!(
        !o.stderr.contains("unrecognized subcommand") && !o.stderr.contains("unexpected argument"),
        "{why}: must be a real refusal, not a usage error: {}",
        o.stderr
    );
}

#[test]
fn class_ask_runs_fde_remote_apply_then_marks_answered() {
    for q in [RATIFY_Q, GRANT_Q] {
        let c = Case::new("r9-ok", q, 0);
        let file = c.good();
        let o = c.apply(&file);
        assert_eq!(o.code, 0, "{}", o.both());
        let calls = c.fde_calls();
        assert_eq!(calls.lines().count(), 1, "fde runs exactly once: {calls:?}");
        assert!(
            calls.contains("remote-apply")
                && calls.contains(&format!("--ask-id {ASK_ID}"))
                && calls.contains(&format!("--answer-file {file}")),
            "argv carries only the ask id and the answer file: {calls:?}"
        );
        let v: serde_json::Value = serde_json::from_slice(&c.rec()).unwrap();
        assert_eq!(v["status"], "answered");
        assert_eq!(v["answer"], "批准する");
    }
}

#[test]
fn signed_rejection_closes_the_class_ask_as_answered() {
    // D R9-Q2: a valid signed answer whose label is not the approve label
    // closes the ask as answered; fde (which does the label check and writes
    // nothing) is still consulted exactly once and exits 0.
    let c = Case::new("r9-reject", RATIFY_Q, 0);
    let pl = c.payload("却下する", now() + 3600);
    let sig = sign(&c.keys, &c.key, &pl);
    let file = c.file(&pl, &sig);
    let o = c.apply(&file);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(c.fde_calls().lines().count(), 1, "fde consulted once");
    let v: serde_json::Value = serde_json::from_slice(&c.rec()).unwrap();
    assert_eq!(v["status"], "answered");
    assert_eq!(v["answer"], "却下する");
}

#[test]
fn class_ask_stays_open_when_fde_refuses() {
    let c = Case::new("r9-fde-refuses", RATIFY_Q, 1);
    let file = c.good();
    let before = c.rec();
    let o = c.apply(&file);
    assert_real_refusal(&o, "fde refused (e.g. stale sha): apply-signed must refuse");
    assert_eq!(
        c.fde_calls().lines().count(),
        1,
        "premise: fde was actually consulted"
    );
    assert_eq!(before, c.rec(), "the ask must stay open and byte-identical");
}

#[test]
fn class_ask_stays_open_when_fde_cannot_run() {
    let c = Case::new("r9-no-fde", GRANT_Q, 0);
    std::fs::remove_file(c.f.shim.join("fde")).unwrap();
    let file = c.good();
    let before = c.rec();
    let o = c.apply(&file);
    assert_real_refusal(&o, "cannot run the class action -> restrictive");
    assert_eq!(before, c.rec());
}

#[test]
fn tampered_expired_or_unsigned_never_reach_fde() {
    let c = Case::new("r9-bad-sig", RATIFY_Q, 0);
    let before = c.rec();
    // tampered: signed 批准する, payload says 却下する
    let good = c.payload("批准する", now() + 3600);
    let sig = sign(&c.keys, &c.key, &good);
    let tampered = good.replace("批准する", "却下する");
    let f = c.file(&tampered, &sig);
    assert_real_refusal(&c.apply(&f), "tampered payload");
    // expired
    let pl = c.payload("批准する", now() - 10);
    let sig = sign(&c.keys, &c.key, &pl);
    let f = c.file(&pl, &sig);
    assert_real_refusal(&c.apply(&f), "expired");
    // unsigned
    let f = c.file(&good, "");
    assert_real_refusal(&c.apply(&f), "unsigned");
    assert_eq!(
        c.fde_calls(),
        "",
        "fde must not be consulted before the signature verifies"
    );
    assert_eq!(before, c.rec());
}

#[test]
fn non_class_ask_never_runs_fde() {
    let c = Case::new("r9-plain", "Which database should the migration target?", 1);
    let file = c.good();
    let o = c.apply(&file);
    assert_eq!(
        o.code,
        0,
        "a plain ask applies as in R1 even if fde would fail: {}",
        o.both()
    );
    assert_eq!(c.fde_calls(), "");
}

#[test]
fn verify_signed_is_read_only_and_exit_status_is_the_verdict() {
    let c = Case::new("r9-verify", RATIFY_Q, 0);
    let file = c.good();
    let before = c.rec();
    let o = c.verify(&file);
    assert_eq!(o.code, 0, "a valid signed answer verifies: {}", o.both());
    assert_eq!(before, c.rec(), "verify-signed writes nothing");
    // so the same file still applies afterwards (the nonce was not consumed)
    assert_eq!(c.apply(&file).code, 0);
    let pl = c.payload("批准する", now() + 3600);
    let bad = c.file(&pl.replace("answer-v1", "answer-v9"), "garbage");
    assert_real_refusal(&c.verify(&bad), "an unverifiable file");
}
