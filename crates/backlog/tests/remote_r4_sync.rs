#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R4 (§4.5, §5, §9 R4, §10 fail-closed 2-3):
//! outbox/inbox synchronisation against a FAKE transport (a directory standing
//! in for the relay). No network.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first. The
//! R1/R2 contract (answer file, payload, trusted-keys, machine-id, ask record
//! layout) is reused from tests/remote_r1_apply_signed.rs; helpers are copied.
//!
//! CLI under test (chosen by the test author; D candidate):
//!
//! ```text
//! backlog remote sync --transport-dir <D>
//! ```
//!
//! Choices pinned here (spec leaves them open):
//!
//! - Publish: every `open` ask record that carries `options` + `question_fp`
//!   is written to `<D>/outbox-published/<machine>/<ask-id>.json` as JSON with
//!   `ask_id`, `machine`, `question`, `options`, `question_fp`. Answered asks
//!   are never published. "Published" means the file is in the transport.
//! - Fetch: every `*.json` in `<D>/answers/<machine>/` is an R1 answer file.
//!   Each is verified/applied through the R1/R2 path. A file that is refused
//!   is reported ("rejected", naming the file) and its bytes are kept under
//!   `$HOME/.harness/remote/quarantine/` (accepted copies may go to `inbox/`).
//! - Outbox: `$HOME/.harness/remote/outbox/` holds pending publishes (a file
//!   whose name or content mentions the ask id) while the transport is
//!   broken; a later sync publishes them.
//! - Transport missing/unwritable -> exit != 0, message has "unreachable" and
//!   "not published". Unreadable answers dir -> exit != 0, message has "fetch
//!   failed" and never "no answers".
//! - machine id: first line of `$HOME/.harness/remote/machine-id` (R1).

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

fn lc(o: &common::Out) -> String {
    o.both().to_lowercase()
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, out);
        } else {
            out.push(p);
        }
    }
}

struct Case {
    f: Fixture,
    keys: PathBuf,
    key: PathBuf,
    record: PathBuf,
    transport: PathBuf,
}

impl Case {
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
        plant(&record, "task-0001", "open");
        let transport = f.home.join("relay");
        Case {
            f,
            keys,
            key,
            record,
            transport,
        }
    }

    fn mk_transport(&self) {
        std::fs::create_dir_all(self.transport.join("answers").join(MACHINE)).unwrap();
        std::fs::create_dir_all(self.transport.join("outbox-published").join(MACHINE)).unwrap();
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

    fn published(&self, id: &str) -> PathBuf {
        self.transport
            .join("outbox-published")
            .join(MACHINE)
            .join(format!("{id}.json"))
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

    /// Writes a signed answer into the transport's answers dir.
    fn drop_answer(&self, name: &str, payload: &str, signature: &str) -> PathBuf {
        let p = self.transport.join("answers").join(MACHINE).join(name);
        let v = serde_json::json!({"payload": payload, "signature": signature});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p
    }

    fn record_json(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&self.record).unwrap()).unwrap()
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

/// A refusal that is a real one, not a clap usage error.
fn not_usage_error(o: &common::Out) {
    let l = lc(o);
    assert!(
        !l.contains("unrecognized subcommand") && !l.contains("unexpected argument"),
        "must be a real subcommand, not a usage error: {}",
        o.both()
    );
}

#[test]
fn t1_open_ask_is_published_and_answered_is_not() {
    let c = Case::new("r4-publish");
    // A second, already answered ask must never be published.
    let answered = c
        .record
        .parent()
        .unwrap()
        .join("task-0002-1700000000000000001.json");
    plant(&answered, "task-0002", "answered");
    c.mk_transport();

    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(o.code, 0, "sync against a healthy transport: {}", o.both());

    let p = c.published(ASK_ID);
    assert!(p.is_file(), "open ask must be published at {}", p.display());
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["ask_id"], ASK_ID);
    assert_eq!(v["machine"], MACHINE);
    assert_eq!(v["question"], QUESTION);
    assert_eq!(v["question_fp"], fp(QUESTION, &OPTS).as_str());
    let opts = v["options"].as_array().expect("options array");
    assert_eq!(opts.len(), 2);
    assert_eq!(opts[0]["label"], "Postgres");
    assert_eq!(opts[0]["description"], "Use the managed Postgres instance");
    assert_eq!(opts[1]["label"], "SQLite");

    let mut all = Vec::new();
    files_under(&c.transport, &mut all);
    for f in &all {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let body = std::fs::read_to_string(f).unwrap_or_default();
        assert!(
            !name.contains("task-0002") && !body.contains("task-0002"),
            "answered ask must not be published: {}",
            f.display()
        );
    }

    // Idempotent: a second sync neither fails nor changes the published bytes.
    let before = std::fs::read(&p).unwrap();
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "second sync: {}", o2.both());
    assert_eq!(std::fs::read(&p).unwrap(), before);
}

#[test]
fn t2_valid_answer_is_applied_invalid_is_reported_and_quarantined() {
    let c = Case::new("r4-fetch");
    c.mk_transport();

    // Invalid: signed, then payload changed.
    let good = c.payload("SQLite", "n-bad");
    let sig = sign(&c.keys, &c.key, &good);
    let tampered = good.replacen("n-bad", "n-bax", 1);
    assert_ne!(tampered, good);
    let bad = c.drop_answer("ans-bad.json", &tampered, &sig);

    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(
        c.record_json()["status"],
        "open",
        "an invalid answer must not be applied: {}",
        o.both()
    );
    assert!(
        lc(&o).contains("rejected") && lc(&o).contains("ans-bad"),
        "the refusal must be reported, naming the file: {}",
        o.both()
    );
    let bad_bytes = std::fs::read(&bad).unwrap();
    let mut kept = Vec::new();
    files_under(
        &c.f.home.join(".harness").join("remote").join("quarantine"),
        &mut kept,
    );
    assert!(
        kept.iter().any(|p| std::fs::read(p).unwrap() == bad_bytes),
        "rejected answer bytes must be kept under .harness/remote/quarantine: {kept:?}"
    );

    // The refused file is inspected in quarantine; remove it from the transport,
    // because a refused answer still present keeps every sync nonzero
    // (review d911 F1, tests/remote_r4_repeat_refusal.rs).
    std::fs::remove_file(&bad).unwrap();

    // Valid: applied through R1/R2 (ask open -> answered).
    let pl = c.payload("Postgres", "n-good");
    let sg = sign(&c.keys, &c.key, &pl);
    c.drop_answer("ans-good.json", &pl, &sg);
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "a valid answer is not an error: {}", o2.both());
    let v = c.record_json();
    assert_eq!(v["status"], "answered", "{}", o2.both());
    assert_eq!(v["answer"], "Postgres");
}

#[test]
fn t3_unreachable_transport_keeps_outbox_and_never_claims_success() {
    let c = Case::new("r4-unreach");
    let before = std::fs::read(&c.record).unwrap();
    // transport dir does not exist at all
    let o = c.sync();
    not_usage_error(&o);
    assert_ne!(o.code, 0, "publish failure must not exit 0: {}", o.both());
    let l = lc(&o);
    assert!(
        l.contains("unreachable") && l.contains("not published"),
        "must say unreachable / not published: {}",
        o.both()
    );
    assert_eq!(
        std::fs::read(&c.record).unwrap(),
        before,
        "local ask unchanged"
    );

    let mut pending = Vec::new();
    files_under(
        &c.f.home.join(".harness").join("remote").join("outbox"),
        &mut pending,
    );
    assert!(
        pending.iter().any(|p| {
            p.to_string_lossy().contains(ASK_ID)
                || std::fs::read_to_string(p)
                    .unwrap_or_default()
                    .contains(ASK_ID)
        }),
        "the pending publish must stay in the outbox: {pending:?}"
    );

    // Unwritable transport behaves the same.
    std::fs::create_dir_all(&c.transport).unwrap();
    chmod(&c.transport, 0o555);
    let _g = RestoreMode(c.transport.clone(), 0o755);
    let o2 = c.sync();
    assert_ne!(o2.code, 0, "unwritable transport: {}", o2.both());
    assert!(
        lc(&o2).contains("not published"),
        "unwritable: must say not published: {}",
        o2.both()
    );
    assert!(!c.published(ASK_ID).exists());
    chmod(&c.transport, 0o755);

    // Transport restored: the retained publish goes out.
    c.mk_transport();
    let o3 = c.sync();
    assert_eq!(o3.code, 0, "restored transport: {}", o3.both());
    assert!(
        c.published(ASK_ID).is_file(),
        "pending publish must be sent once the transport is back"
    );
}

#[test]
fn t4_fetch_failure_is_recorded_as_failed_not_as_no_answers() {
    let c = Case::new("r4-fetchfail");
    c.mk_transport();
    let pl = c.payload("Postgres", "n-ff");
    let sg = sign(&c.keys, &c.key, &pl);
    c.drop_answer("ans-1.json", &pl, &sg);
    let answers = c.transport.join("answers").join(MACHINE);
    chmod(&answers, 0o000);
    let _g = RestoreMode(answers.clone(), 0o755);

    let o = c.sync();
    not_usage_error(&o);
    assert_ne!(o.code, 0, "a failed fetch must not exit 0: {}", o.both());
    let l = lc(&o);
    assert!(
        l.contains("fetch failed"),
        "must say fetch failed: {}",
        o.both()
    );
    assert!(
        !l.contains("no answers"),
        "a failed fetch must never read as 'no answers': {}",
        o.both()
    );
    assert_eq!(c.record_json()["status"], "open");

    // Recovery: once readable, the answer is fetched and applied.
    chmod(&answers, 0o755);
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "after recovery: {}", o2.both());
    assert_eq!(c.record_json()["status"], "answered");
}

#[test]
fn t5_local_park_and_claim_work_while_transport_is_broken() {
    let f = Fixture::new("r4-independence");
    let remote = f.home.join(".harness").join("remote");
    std::fs::create_dir_all(&remote).unwrap();
    std::fs::write(remote.join("machine-id"), format!("{MACHINE}\n")).unwrap();
    let dead = f.home.join("no-such-relay");
    let dead_s = dead.to_str().unwrap().to_owned();

    let a = f.add("task needing a human");
    let b = f.add("another task");
    let s1 = [("CLAUDE_CODE_SESSION_ID", "sess-r4-1111")];
    let o = f.run_env(&["next", "--claim"], &s1);
    assert_eq!(o.code, 0, "{}", o.both());
    let claimed: serde_json::Value = serde_json::from_str(o.stdout.trim()).unwrap();
    let first = claimed["id"].as_str().unwrap().to_owned();
    assert!(first == a || first == b);

    let qf = f.home.join("q.txt");
    std::fs::write(&qf, QUESTION).unwrap();
    let of = f.home.join("o.json");
    std::fs::write(
        &of,
        serde_json::to_vec(&serde_json::json!(
            [{"label": "Postgres", "description": "pg"}, {"label": "SQLite", "description": "sq"}]
        ))
        .unwrap(),
    )
    .unwrap();

    // Break the transport first: sync fails...
    let so = f.run_env(&["remote", "sync", "--transport-dir", &dead_s], &[]);
    not_usage_error(&so);
    assert_ne!(so.code, 0, "sync to a dead transport: {}", so.both());
    assert!(lc(&so).contains("unreachable"), "{}", so.both());

    // ...and local park/claim are unaffected.
    let p = f.run_env(
        &[
            "ask",
            "park",
            "--task",
            &first,
            "--question-file",
            qf.to_str().unwrap(),
            "--options-file",
            of.to_str().unwrap(),
        ],
        &s1,
    );
    assert_eq!(p.code, 0, "park must not depend on the relay: {}", p.both());

    let so2 = f.run_env(&["remote", "sync", "--transport-dir", &dead_s], &[]);
    assert_ne!(so2.code, 0, "{}", so2.both());
    let n = f.run_env(&["next", "--claim"], &s1);
    assert_eq!(
        n.code,
        0,
        "claim must not depend on the relay: {}",
        n.both()
    );
    let v: serde_json::Value = serde_json::from_str(n.stdout.trim()).unwrap();
    assert_ne!(
        v["id"].as_str().unwrap(),
        first,
        "the other task is claimed"
    );
}
