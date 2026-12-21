// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R1 (§4.1, §4.3, §4.4, §8 D2/D3, §9 R1):
//! a signed answer file is verified LOCALLY (trusted-keys + the open ask
//! record) and only then applied (ask open -> answered). No network.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first.
//!
//! CLI under test (chosen by the test author; D candidate, see the commit body):
//!
//! ```text
//! backlog ask apply-signed --answer-file <F>
//! ```
//!
//! Contract the tests pin down (spec gaps filled by the test author):
//!
//! - Answer file = JSON `{"payload": "<text>", "signature": "<armored SSHSIG>"}`.
//!   `payload` is the canonical `answer-v1` message, UTF-8 lines:
//!   `answer-v1`, `ask-id: <ask record file stem>`, `question-fp: <64 hex>`,
//!   `answer: <option label verbatim>`, `target-machine: <id>`,
//!   `nonce: <unique>`, `issued_at: <unix s>`, `expires_at: <unix s>`.
//!   `signature` signs the payload bytes exactly (`ssh-keygen -Y sign`).
//! - OpenSSH signing (spec D2), namespace fixed to `harness-answer-v1@yukineko`.
//! - trusted-keys: `$HOME/.harness/remote/trusted-keys`, `allowed_signers`
//!   format, with `namespaces="harness-answer-v1@yukineko"`.
//! - this machine's id: first line of `$HOME/.harness/remote/machine-id`
//!   (spec leaves it open; unreadable/empty -> refuse).
//! - ask record: `$HOME/.backlog/asks/<any-slug>/<ask-id>.json`, found by
//!   `ask-id` (= file stem) across slugs. Besides today's fields it stores
//!   `options` (`[{"label","description"}]`) and `question_fp` (U1, §4.4).
//! - question-fp = lowercase hex SHA-256 of: `question`, then for each option
//!   in order `"\n" + label + "\x1f" + description`.
//! - success: exit 0, record becomes `status:"answered"`, `answer:<label>`,
//!   every other field unchanged. Every refusal: exit != 0 and the record file
//!   is byte-identical. Refusals must be real refusals, not clap usage errors.
//!
//! Everything runs against the Fixture's isolated HOME.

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
        let rec = serde_json::json!({
            "task_id": "task-0001",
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
        Case {
            f,
            keys,
            key,
            record,
        }
    }

    fn payload(&self, ask_id: &str, fpv: &str, answer: &str, machine: &str) -> String {
        self.payload_t(ask_id, fpv, answer, machine, now() - 60, now() + 3600)
    }

    fn payload_t(
        &self,
        ask_id: &str,
        fpv: &str,
        answer: &str,
        machine: &str,
        issued: i64,
        expires: i64,
    ) -> String {
        format!(
            "answer-v1\nask-id: {ask_id}\nquestion-fp: {fpv}\nanswer: {answer}\n\
             target-machine: {machine}\nnonce: n-{}\nissued_at: {issued}\nexpires_at: {expires}\n",
            now()
        )
    }

    fn good_payload(&self) -> String {
        self.payload(ASK_ID, &fp(QUESTION, &OPTS), "Postgres", MACHINE)
    }

    fn answer_file(&self, payload: &str, signature: &str) -> String {
        let p = self.f.home.join("answer.json");
        let v = serde_json::json!({"payload": payload, "signature": signature});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn signed_file(&self, payload: &str) -> String {
        let sig = sign(&self.keys, &self.key, payload);
        self.answer_file(payload, &sig)
    }

    fn apply(&self, file: &str) -> common::Out {
        self.f
            .run_env(&["ask", "apply-signed", "--answer-file", file], &[])
    }

    fn record_bytes(&self) -> Vec<u8> {
        std::fs::read(&self.record).unwrap()
    }

    /// Run apply, require a REAL refusal (non-zero, not a usage error) and an
    /// untouched record.
    fn assert_refused(&self, file: &str, why: &str) {
        let before = self.record_bytes();
        let o = self.apply(file);
        assert_ne!(o.code, 0, "{why}: must exit non-zero: {}", o.both());
        assert!(
            !o.stderr.contains("unrecognized subcommand")
                && !o.stderr.contains("unexpected argument"),
            "{why}: the refusal must be a verification refusal, not a usage error: {}",
            o.stderr
        );
        assert_eq!(
            before,
            self.record_bytes(),
            "{why}: the ask record must be byte-identical"
        );
    }
}

#[test]
fn valid_signed_answer_is_applied() {
    let c = Case::new("r1-valid");
    let file = c.signed_file(&c.good_payload());
    let o = c.apply(&file);
    assert_eq!(o.code, 0, "a valid signed answer must apply: {}", o.both());
    let v: serde_json::Value = serde_json::from_slice(&c.record_bytes()).unwrap();
    assert_eq!(v["status"], "answered");
    assert_eq!(v["answer"], "Postgres");
    assert_eq!(v["task_id"], "task-0001");
    assert_eq!(v["question"], QUESTION);
    assert_eq!(v["question_fp"], fp(QUESTION, &OPTS));
    assert_eq!(v["options"].as_array().unwrap().len(), 2);
    assert_eq!(v["parked_at"], 1_700_000_000);
}

#[test]
fn unsigned_answer_is_refused() {
    let c = Case::new("r1-unsigned");
    let file = c.answer_file(&c.good_payload(), "");
    c.assert_refused(&file, "empty signature");
}

#[test]
fn signature_field_missing_is_refused() {
    let c = Case::new("r1-nosigfield");
    let p = c.f.home.join("answer.json");
    let v = serde_json::json!({"payload": c.good_payload()});
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    c.assert_refused(p.to_str().unwrap(), "no signature field");
}

#[test]
fn tampered_payload_bad_signature_is_refused() {
    let c = Case::new("r1-badsig");
    let good = c.good_payload();
    let sig = sign(&c.keys, &c.key, &good);
    // 1-char change after signing: nonce differs, everything else verifies.
    let tampered = good.replacen("nonce: n-", "nonce: x-", 1);
    assert_ne!(tampered, good);
    let file = c.answer_file(&tampered, &sig);
    c.assert_refused(&file, "payload changed after signing");
}

#[test]
fn signer_not_in_trusted_keys_is_refused() {
    let c = Case::new("r1-untrusted");
    let other = keygen(&c.keys, "stranger");
    let payload = c.good_payload();
    let sig = sign(&c.keys, &other, &payload);
    let file = c.answer_file(&payload, &sig);
    c.assert_refused(&file, "valid signature by a key not in trusted-keys");
}

#[test]
fn target_machine_mismatch_is_refused() {
    let c = Case::new("r1-machine");
    let p = c.payload(ASK_ID, &fp(QUESTION, &OPTS), "Postgres", "machine-beta");
    let file = c.signed_file(&p);
    c.assert_refused(&file, "target-machine is another machine");
}

#[test]
fn missing_machine_id_is_refused() {
    let c = Case::new("r1-nomachineid");
    std::fs::remove_file(c.f.home.join(".harness/remote/machine-id")).unwrap();
    let file = c.signed_file(&c.good_payload());
    c.assert_refused(&file, "this machine's id cannot be determined");
}

#[test]
fn fp_mismatch_option_description_rewritten_is_refused() {
    let c = Case::new("r1-fp-desc");
    // The human signed over a relay-rewritten description (1 char differs).
    let shown = [OPTS[0], ("SQLite", "Use a local SQLite fil3")];
    let p = c.payload(ASK_ID, &fp(QUESTION, &shown), "Postgres", MACHINE);
    let file = c.signed_file(&p);
    c.assert_refused(&file, "question-fp over a different option description");
}

#[test]
fn fp_mismatch_question_rewritten_is_refused() {
    let c = Case::new("r1-fp-question");
    let p = c.payload(
        ASK_ID,
        &fp("Which database should the migration target!", &OPTS),
        "Postgres",
        MACHINE,
    );
    let file = c.signed_file(&p);
    c.assert_refused(&file, "question-fp over a different question");
}

#[test]
fn label_not_among_stored_options_is_refused() {
    let c = Case::new("r1-label");
    let p = c.payload(ASK_ID, &fp(QUESTION, &OPTS), "MySQL", MACHINE);
    let file = c.signed_file(&p);
    c.assert_refused(&file, "answer is not a stored option label");
}

#[test]
fn label_is_matched_exactly_not_by_case() {
    let c = Case::new("r1-label-case");
    let p = c.payload(ASK_ID, &fp(QUESTION, &OPTS), "postgres", MACHINE);
    let file = c.signed_file(&p);
    c.assert_refused(&file, "label differs only by case");
}

#[test]
fn expired_answer_is_refused() {
    let c = Case::new("r1-expired");
    let p = c.payload_t(
        ASK_ID,
        &fp(QUESTION, &OPTS),
        "Postgres",
        MACHINE,
        now() - 7200,
        now() - 3600,
    );
    let file = c.signed_file(&p);
    c.assert_refused(&file, "expires_at in the past");
}

#[test]
fn future_issued_at_is_refused() {
    let c = Case::new("r1-future");
    let p = c.payload_t(
        ASK_ID,
        &fp(QUESTION, &OPTS),
        "Postgres",
        MACHINE,
        now() + 7200,
        now() + 10_800,
    );
    let file = c.signed_file(&p);
    c.assert_refused(&file, "issued_at in the future");
}

#[test]
fn unknown_ask_id_is_refused() {
    let c = Case::new("r1-noask");
    let p = c.payload(
        "task-9999-1",
        &fp(QUESTION, &OPTS),
        "Postgres",
        MACHINE,
    );
    let file = c.signed_file(&p);
    c.assert_refused(&file, "ask-id does not exist");
}

#[test]
fn already_answered_ask_is_refused() {
    let c = Case::new("r1-answered");
    let mut v: serde_json::Value = serde_json::from_slice(&c.record_bytes()).unwrap();
    v["status"] = "answered".into();
    v["answer"] = "SQLite".into();
    std::fs::write(&c.record, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let file = c.signed_file(&c.good_payload());
    c.assert_refused(&file, "ask is already answered");
}

#[test]
fn unreadable_trusted_keys_is_refused() {
    let c = Case::new("r1-nokeys");
    std::fs::remove_file(c.f.home.join(".harness/remote/trusted-keys")).unwrap();
    let file = c.signed_file(&c.good_payload());
    c.assert_refused(&file, "trusted-keys missing");
}

#[test]
fn trusted_keys_that_is_a_directory_is_refused() {
    let c = Case::new("r1-keysdir");
    let tk = c.f.home.join(".harness/remote/trusted-keys");
    std::fs::remove_file(&tk).unwrap();
    std::fs::create_dir(&tk).unwrap();
    let file = c.signed_file(&c.good_payload());
    c.assert_refused(&file, "trusted-keys unreadable (is a directory)");
}

#[test]
fn empty_trusted_keys_is_refused() {
    let c = Case::new("r1-emptykeys");
    std::fs::write(c.f.home.join(".harness/remote/trusted-keys"), "").unwrap();
    let file = c.signed_file(&c.good_payload());
    c.assert_refused(&file, "trusted-keys empty");
}

#[test]
fn empty_answer_file_is_refused() {
    let c = Case::new("r1-emptyfile");
    let p = c.f.home.join("answer.json");
    std::fs::write(&p, "").unwrap();
    c.assert_refused(p.to_str().unwrap(), "empty answer file");
}

#[test]
fn unparseable_answer_file_is_refused() {
    let c = Case::new("r1-garbage");
    let p = c.f.home.join("answer.json");
    std::fs::write(&p, "{ this is not json").unwrap();
    c.assert_refused(p.to_str().unwrap(), "unparseable answer file");
}

#[test]
fn signed_but_unparseable_payload_is_refused() {
    let c = Case::new("r1-badpayload");
    let file = c.signed_file("this is signed but is not an answer-v1 message\n");
    c.assert_refused(&file, "payload is not answer-v1");
}

#[test]
fn missing_answer_file_is_refused() {
    let c = Case::new("r1-nofile");
    let missing = c.f.home.join("does-not-exist.json");
    c.assert_refused(missing.to_str().unwrap(), "answer file does not exist");
}

// ---- U1: park must store the options and the digest -----------------------

fn json_files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            json_files_under(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

#[test]
fn park_with_options_file_stores_options_and_question_fp() {
    // U1 (spec §10): the ask record has no options today; R1 needs them stored
    // at park time together with the §4.4 digest. CLI: `ask park ... --options-file F`
    // where F is a JSON array of {"label","description"}.
    let f = Fixture::new("r1-park-options");
    let sess = [("CLAUDE_CODE_SESSION_ID", "sess-r1-park")];
    let id = f.add("task needing a human");
    let o = f.run_env(&["next", "--claim"], &sess);
    assert_eq!(o.code, 0, "claim must succeed: {}", o.both());
    let qf = f.home.join("question.txt");
    std::fs::write(&qf, QUESTION).unwrap();
    let of = f.home.join("options.json");
    let opts: Vec<_> = OPTS
        .iter()
        .map(|(l, d)| serde_json::json!({"label": l, "description": d}))
        .collect();
    std::fs::write(&of, serde_json::to_vec(&opts).unwrap()).unwrap();
    let o = f.run_env(
        &[
            "ask",
            "park",
            "--task",
            &id,
            "--question-file",
            qf.to_str().unwrap(),
            "--options-file",
            of.to_str().unwrap(),
        ],
        &sess,
    );
    assert_eq!(o.code, 0, "park with options must succeed: {}", o.both());
    let mut files = Vec::new();
    json_files_under(&f.home.join(".backlog").join("asks"), &mut files);
    assert_eq!(files.len(), 1, "exactly one ask record");
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
    assert_eq!(v["options"], serde_json::Value::Array(opts));
    assert_eq!(v["question_fp"], fp(QUESTION, &OPTS));
}
