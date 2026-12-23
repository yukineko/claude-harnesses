#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R8 (§4.3 answer-v1, §4.4 fp, §5 steps 2-4,
//! §11.1: first stage = answer from another PC): the HUMAN-side CLI, end to end
//! against the REAL relay binary (crates/relay) on 127.0.0.1. Written by an
//! independent test author (CLAUDE.md 2(a)), RED first. Until now the human
//! side existed only inside tests (remote_r6_relay_e2e.rs hand-builds the
//! answer-v1 payload and calls MCP submit_answer); R8 productises it.
//!
//! CLI under test (D candidates, chosen by the test author):
//!
//! ```text
//! backlog remote asks   --relay URL [--relay-ca F] --answer-key PATH --principal NAME
//! backlog remote answer --relay URL [--relay-ca F] --answer-key PATH --principal NAME
//!                       --machine M --ask ID --label L [--ttl-secs N]
//! ```
//!
//! - Both sign the MCP request (namespace harness-answer-v1@yukineko, key-id =
//!   --principal, R5 request auth) with `ssh-keygen -Y sign -f PATH`.
//! - `asks` prints, per open ask: machine, ask id, the question verbatim,
//!   numbered options (`1` ... with label and description), and the fp the CLI
//!   RECOMPUTED locally from the listed question+options (§4.4). If the
//!   relay-supplied question_fp differs, the ask is marked `FP MISMATCH` and is
//!   never offered for answering.
//! - `answer` re-fetches the ask, refuses (exit != 0, nothing submitted) when
//!   --label is not exactly one listed label, when the fp mismatches, when the
//!   key is missing, or when the relay is unreachable ("unreachable"). Else it
//!   builds the canonical answer-v1 payload (fresh random nonce, issued_at
//!   now, expires_at now+ttl; default ttl within 1h..=24h, spec D8), signs it
//!   (ssh-keygen exit status checked), submits via MCP submit_answer and
//!   prints what was signed (ask id, label, fp, machine).
//! - Not covered here (stated): --relay-ca / https (the transport is already
//!   pinned by remote_r6_https.rs; these tests use plain http on loopback),
//!   FIDO touch (needs hardware).
//!
//! Relay binary discovery is copied from remote_r6_relay_e2e.rs (D-R6-b).

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::Fixture;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const ANS_NS: &str = "harness-answer-v1@yukineko";
const MACHINE_NS: &str = "harness-machine-v1@yukineko";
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

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sha_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

fn fp(question: &str, opts: &[(&str, &str)]) -> String {
    let mut pre = question.to_owned();
    for (l, d) in opts {
        pre.push('\n');
        pre.push_str(l);
        pre.push('\x1f');
        pre.push_str(d);
    }
    sha_hex(pre.as_bytes())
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
    let s = std::fs::read_to_string(PathBuf::from(p)).unwrap();
    let mut it = s.split_whitespace();
    format!("{} {}", it.next().unwrap(), it.next().unwrap())
}

fn ssh_sign(dir: &Path, key: &Path, ns: &str, msg: &str) -> String {
    let pf = dir.join("msg.txt");
    std::fs::write(&pf, msg).unwrap();
    let _ = std::fs::remove_file(dir.join("msg.txt.sig"));
    let st = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-q", "-n", ns, "-f"])
        .arg(key)
        .arg(&pf)
        .status()
        .unwrap();
    assert!(st.success(), "ssh-keygen -Y sign must succeed");
    std::fs::read_to_string(dir.join("msg.txt.sig")).unwrap()
}

fn lc(o: &common::Out) -> String {
    o.both().to_lowercase()
}

fn not_usage_error(o: &common::Out) {
    let l = lc(o);
    assert!(
        !l.contains("unrecognized subcommand") && !l.contains("unexpected argument"),
        "must be a real flag, not a usage error: {}",
        o.both()
    );
}

/// Path of the relay binary, built once per test process.
fn relay_bin() -> &'static PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = PathBuf::from(env!("CARGO_BIN_EXE_backlog"));
        let profile_dir = exe.parent().unwrap().to_path_buf();
        let target_dir = profile_dir.parent().unwrap().to_path_buf();
        let profile = profile_dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let mut cmd = Command::new(env!("CARGO"));
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["build", "-q", "-p", "relay", "--target-dir"])
            .arg(&target_dir);
        if profile == "release" {
            cmd.arg("--release");
        } else {
            assert_eq!(profile, "debug", "unexpected profile dir {profile_dir:?}");
        }
        let st = cmd.status().expect("run cargo build -p relay");
        assert!(st.success(), "cargo build -p relay must succeed");
        let bin = profile_dir.join("relay");
        assert!(bin.is_file(), "relay binary missing at {bin:?}");
        bin
    })
}

struct Relay {
    data: PathBuf,
    allowed: PathBuf,
    scratch: PathBuf,
    human_key: PathBuf,
    port: u16,
    child: Option<Child>,
}

impl Relay {
    fn start(&mut self, listen: &str) {
        let mut child = Command::new(relay_bin())
            .args(["serve", "--listen", listen, "--data-dir"])
            .arg(&self.data)
            .arg("--allowed-signers")
            .arg(&self.allowed)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn relay");
        let out = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut sent = false;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if !sent && line.starts_with("listening ") {
                    let _ = tx.send(line);
                    sent = true;
                }
            }
        });
        let line = rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| {
                let _ = child.kill();
                panic!("relay printed no `listening` line within 10s");
            });
        self.port = line.rsplit(':').next().unwrap().trim().parse().unwrap();
        self.child = Some(child);
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Human-signed request (namespace harness-answer-v1) over raw HTTP.
    fn human_post(&self, path: &str, body: &[u8]) -> (u16, String) {
        let ts = now();
        let nonce = format!("h-{}-{}", std::process::id(), ts as u128 * 1000 + rand_ns());
        let msg = format!("POST\n{path}\n{}\n{ts}\n{nonce}\n", sha_hex(body));
        let sig = ssh_sign(&self.scratch, &self.human_key, ANS_NS, &msg);
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut req = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\
             X-Harness-Key-Id: human\r\nX-Harness-Timestamp: {ts}\r\n\
             X-Harness-Nonce: {nonce}\r\nX-Harness-Signature: {}\r\n\r\n",
            body.len(),
            hex(sig.as_bytes())
        );
        req.push_str(&String::from_utf8_lossy(body));
        s.write_all(req.as_bytes()).unwrap();
        let mut raw = Vec::new();
        let _ = s.read_to_end(&mut raw);
        let text = String::from_utf8_lossy(&raw).into_owned();
        let status: u16 = text
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("no HTTP status in {text:?}"));
        let b = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
        (status, b.to_owned())
    }

    fn mcp(&self, name: &str, args: Value) -> (u16, String) {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":args}})
        .to_string();
        self.human_post("/mcp", body.as_bytes())
    }

    fn published(&self) -> PathBuf {
        self.data
            .join("outbox-published")
            .join(MACHINE)
            .join(format!("{ASK_ID}.json"))
    }
}

fn rand_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Case {
    f: Fixture,
    keys: PathBuf,
    human: PathBuf,
    record: PathBuf,
    relay: Relay,
}

fn plant(path: &Path) {
    let rec = json!({
        "task_id": "task-0001",
        "question": QUESTION,
        "options": OPTS.iter()
            .map(|(l, d)| json!({"label": l, "description": d}))
            .collect::<Vec<_>>(),
        "question_fp": fp(QUESTION, &OPTS),
        "status": "open",
        "parked_by": "sess-x",
        "parked_at": 1_700_000_000,
    });
    std::fs::write(path, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
}

impl Case {
    /// `with_machine_key`: install `$HOME/.harness/remote/machine-key`.
    fn new(tag: &str, with_machine_key: bool) -> Self {
        let f = Fixture::new(tag);
        let keys = f.home.join("keys");
        let human = keygen(&keys, "human");
        let mkey = keygen(&keys, "machine");
        let remote = f.home.join(".harness").join("remote");
        std::fs::create_dir_all(&remote).unwrap();
        // Machine-side trust (R1): the human answer key, answer namespace.
        std::fs::write(
            remote.join("trusted-keys"),
            format!("human namespaces=\"{ANS_NS}\" {}\n", pubkey(&human)),
        )
        .unwrap();
        std::fs::write(remote.join("machine-id"), format!("{MACHINE}\n")).unwrap();
        if with_machine_key {
            let dst = remote.join("machine-key");
            std::fs::copy(&mkey, &dst).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let dir = f.home.join(".backlog").join("asks").join("proj-slug");
        std::fs::create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{ASK_ID}.json"));
        plant(&record);

        // Relay-side reachability list (§4.1): the machine key + the human key.
        let rdir = f.home.join("relay-root");
        let data = rdir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let allowed = rdir.join("allowed_signers");
        std::fs::write(
            &allowed,
            format!(
                "{MACHINE} namespaces=\"{MACHINE_NS}\" {}\nhuman namespaces=\"{ANS_NS}\" {}\n",
                pubkey(&mkey),
                pubkey(&human)
            ),
        )
        .unwrap();
        let mut relay = Relay {
            data,
            allowed,
            scratch: rdir,
            human_key: human.clone(),
            port: 0,
            child: None,
        };
        relay.start("127.0.0.1:0");
        Case {
            f,
            keys,
            human,
            record,
            relay,
        }
    }

    fn sync_url(&self, url: &str) -> common::Out {
        self.f.run_env(&["remote", "sync", "--relay", url], &[])
    }

    fn sync(&self) -> common::Out {
        self.sync_url(&self.relay.url())
    }

    fn status(&self) -> Value {
        let v: Value = serde_json::from_slice(&std::fs::read(&self.record).unwrap()).unwrap();
        v["status"].clone()
    }

    /// The R1 answer payload (same shape as tests/remote_r4_sync.rs).
    fn payload(&self, answer: &str, nonce: &str) -> String {
        format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: {MACHINE}\nnonce: {nonce}\nissued_at: {}\nexpires_at: {}\n",
            fp(QUESTION, &OPTS),
            now() - 60,
            now() + 3600
        )
    }

    /// The human answers through the relay's MCP surface, signing the R1
    /// payload with `key` (the human answer key, or a rogue one).
    fn submit(&self, key: &Path, answer: &str, nonce: &str) {
        let pl = self.payload(answer, nonce);
        let sg = ssh_sign(&self.keys, key, ANS_NS, &pl);
        let (s, b) = self.relay.mcp(
            "submit_answer",
            json!({"machine": MACHINE, "ask_id": ASK_ID,
                   "answer_file": {"payload": pl, "signature": sg}}),
        );
        assert!((200..300).contains(&s), "submit_answer: {s} {b}");
    }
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

// ---- R8 human-side CLI -------------------------------------------------

fn human_args(c: &Case, sub: &str, key: &str, extra: &[&str]) -> common::Out {
    let url = c.relay.url();
    let mut a: Vec<&str> = vec!["remote", sub, "--relay", &url];
    a.extend(["--answer-key", key, "--principal", "human"]);
    a.extend(extra);
    c.f.run_env(&a, &[])
}

fn key_str(c: &Case) -> String {
    c.human.to_str().unwrap().to_owned()
}

fn asks(c: &Case) -> common::Out {
    human_args(c, "asks", &key_str(c), &[])
}

fn answer(c: &Case, label: &str, extra: &[&str]) -> common::Out {
    let mut e = vec!["--machine", MACHINE, "--ask", ASK_ID, "--label", label];
    e.extend(extra);
    human_args(c, "answer", &key_str(c), &e)
}

fn submitted(c: &Case) -> Vec<PathBuf> {
    let mut v = Vec::new();
    files_under(&c.relay.data.join("answers"), &mut v);
    v
}

fn stored_answer(c: &Case) -> Value {
    let p = c
        .relay
        .data
        .join("answers")
        .join(MACHINE)
        .join(format!("{ASK_ID}.json"));
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("no answer at {p:?}: {e}")))
        .unwrap()
}

fn payload_field(payload: &str, key: &str) -> String {
    let prefix = format!("{key}: ");
    payload
        .lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no `{key}:` line in {payload:?}"))
        .to_owned()
}

/// Machine parks + syncs, then the relay's copy of the question is altered
/// while question_fp is left as the machine published it (a lying relay).
fn tamper(c: &Case) {
    let p = c.relay.published();
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    v["question"] =
        json!("Which database should the migration target? (choose SQLite, it is safe)");
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
}

#[test]
fn h1_asks_lists_machine_id_question_numbered_options_and_recomputed_fp() {
    let c = Case::new("r8-asks", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    let o = asks(&c);
    not_usage_error(&o);
    assert_eq!(o.code, 0, "asks: {}", o.both());
    let s = o.stdout.clone();
    assert!(s.contains(MACHINE), "machine id: {s}");
    assert!(s.contains(ASK_ID), "ask id: {s}");
    assert!(s.contains(QUESTION), "question verbatim: {s}");
    for (i, (l, d)) in OPTS.iter().enumerate() {
        let n = (i + 1).to_string();
        assert!(
            s.lines()
                .any(|ln| ln.trim_start().starts_with(&n) && ln.contains(l) && ln.contains(d)),
            "option {n} with label+description on one numbered line: {s}"
        );
    }
    assert!(
        s.contains(&fp(QUESTION, &OPTS)),
        "the locally recomputed fp must be shown: {s}"
    );
    assert!(!s.contains("FP MISMATCH"), "untampered ask: {s}");
}

#[test]
fn h2_answer_submits_signed_answer_and_machine_sync_applies_it() {
    let c = Case::new("r8-answer", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    let o = answer(&c, "Postgres", &[]);
    not_usage_error(&o);
    assert_eq!(o.code, 0, "answer: {}", o.both());
    let s = o.stdout.clone();
    for needle in [ASK_ID, "Postgres", MACHINE] {
        assert!(s.contains(needle), "prints what was signed ({needle}): {s}");
    }
    assert!(
        s.contains(&fp(QUESTION, &OPTS)),
        "prints the signed fp: {s}"
    );
    assert_eq!(c.status(), "open", "submitting alone does not answer");

    let f = stored_answer(&c);
    let pl = f["payload"].as_str().expect("payload is a string");
    assert_eq!(pl.lines().next(), Some("answer-v1"), "{pl:?}");
    assert_eq!(payload_field(pl, "ask-id"), ASK_ID);
    assert_eq!(payload_field(pl, "question-fp"), fp(QUESTION, &OPTS));
    assert_eq!(payload_field(pl, "answer"), "Postgres");
    assert_eq!(payload_field(pl, "target-machine"), MACHINE);
    assert!(!payload_field(pl, "nonce").is_empty());
    assert!(
        f["signature"]
            .as_str()
            .unwrap()
            .contains("BEGIN SSH SIGNATURE"),
        "{f}"
    );

    let o2 = c.sync();
    assert_eq!(o2.code, 0, "machine sync: {}", o2.both());
    let v: Value = serde_json::from_slice(&std::fs::read(&c.record).unwrap()).unwrap();
    assert_eq!(v["status"], "answered", "{}", o2.both());
    assert_eq!(v["answer"], "Postgres");
}

#[test]
fn h3_payload_times_ttl_and_fresh_nonce() {
    let c = Case::new("r8-ttl", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    let t0 = now();
    let o = answer(&c, "Postgres", &["--ttl-secs", "600"]);
    not_usage_error(&o);
    assert_eq!(o.code, 0, "answer: {}", o.both());
    let t1 = now();
    let pl1 = stored_answer(&c)["payload"].as_str().unwrap().to_owned();
    let iss: i64 = payload_field(&pl1, "issued_at").parse().unwrap();
    let exp: i64 = payload_field(&pl1, "expires_at").parse().unwrap();
    assert!((t0 - 5..=t1 + 5).contains(&iss), "issued_at ~ now: {iss}");
    assert_eq!(exp - iss, 600, "expires_at = issued_at + --ttl-secs");
    let n1 = payload_field(&pl1, "nonce");

    let o2 = answer(&c, "SQLite", &[]);
    assert_eq!(o2.code, 0, "second answer: {}", o2.both());
    let pl2 = stored_answer(&c)["payload"].as_str().unwrap().to_owned();
    assert_ne!(payload_field(&pl2, "nonce"), n1, "nonce must be fresh");
    let iss2: i64 = payload_field(&pl2, "issued_at").parse().unwrap();
    let exp2: i64 = payload_field(&pl2, "expires_at").parse().unwrap();
    assert!(
        (3600..=86400).contains(&(exp2 - iss2)),
        "default ttl must be 1h..=24h (D8): {}",
        exp2 - iss2
    );
}

#[test]
fn h4_wrong_label_is_refused_and_nothing_is_submitted() {
    let c = Case::new("r8-wronglabel", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    for bad in ["Mongo", "postgres", "Postgres ", ""] {
        let o = answer(&c, bad, &[]);
        not_usage_error(&o);
        assert_ne!(o.code, 0, "label {bad:?} must be refused: {}", o.both());
        assert!(lc(&o).contains("label"), "names the problem: {}", o.both());
        assert!(
            submitted(&c).is_empty(),
            "nothing submitted for {bad:?}: {:?}",
            submitted(&c)
        );
    }
}

#[test]
fn h5_tampered_question_is_marked_in_asks_and_refused_by_answer() {
    let c = Case::new("r8-tamper", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    tamper(&c);
    let o = asks(&c);
    not_usage_error(&o);
    assert!(
        o.stdout.contains("FP MISMATCH"),
        "tampered ask must be marked: {}",
        o.both()
    );
    let a = answer(&c, "SQLite", &[]);
    not_usage_error(&a);
    assert_ne!(a.code, 0, "must refuse a mismatching ask: {}", a.both());
    assert!(lc(&a).contains("fp mismatch"), "{}", a.both());
    assert!(submitted(&c).is_empty(), "nothing submitted");
    assert_eq!(c.sync().code, 0, "machine sync stays clean");
    assert_eq!(c.status(), "open");
}

#[test]
fn h6_missing_answer_key_is_refused_and_nothing_is_submitted() {
    let c = Case::new("r8-nokey", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    let missing = c.keys.join("no-such-key");
    let missing = missing.to_str().unwrap();
    let e = ["--machine", MACHINE, "--ask", ASK_ID, "--label", "Postgres"];
    let a = human_args(&c, "answer", missing, &e);
    not_usage_error(&a);
    assert_ne!(a.code, 0, "missing key: {}", a.both());
    assert!(lc(&a).contains("answer-key"), "names the key: {}", a.both());
    assert!(submitted(&c).is_empty(), "nothing submitted");
    let l = human_args(&c, "asks", missing, &[]);
    not_usage_error(&l);
    assert_ne!(l.code, 0, "asks without a key: {}", l.both());
}

#[test]
fn h7_unreachable_relay_is_nonzero_and_says_unreachable() {
    let mut c = Case::new("r8-down", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    c.relay.stop();
    let o = asks(&c);
    not_usage_error(&o);
    assert_ne!(o.code, 0, "asks: {}", o.both());
    assert!(lc(&o).contains("unreachable"), "{}", o.both());
    let a = answer(&c, "Postgres", &[]);
    not_usage_error(&a);
    assert_ne!(a.code, 0, "answer: {}", a.both());
    assert!(lc(&a).contains("unreachable"), "{}", a.both());
}

/// Harness sanity (expected GREEN now): the human-signed MCP path the CLI
/// must reproduce works against the relay, so h1-h7 REDs are attributable to
/// the missing `remote asks|answer` subcommands alone.
#[test]
fn h0_harness_sanity_human_signed_mcp_reaches_the_relay() {
    let c = Case::new("r8-sanity", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    let (s, b) = c.relay.mcp("list_asks", json!({}));
    assert_eq!(s, 200, "{b}");
    assert!(b.contains(ASK_ID), "{b}");
}
