#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! docs/specs/remote-coordination.md R9 (acknowledge): `backlog remote sync
//! --relay URL` acknowledges answers it has dealt with by deleting them at the
//! relay. Written by an independent test author (CLAUDE.md 2(a)), RED first.
//! Helpers are copied from tests/remote_r6_relay_e2e.rs (REAL relay binary on
//! 127.0.0.1); the relay-side DELETE contract is pinned in
//! crates/relay/tests/r9_ack.rs.
//!
//! Orchestrator D record 2026-12-22. The relay keeps ONE answer file per ask
//! (`answers/<machine>/<ask-id>.json`); a later human submit REPLACES it. On
//! the machine, once an ask is answered a later different answer is refused,
//! and since review d911 F1 a refused answer still in the transport keeps
//! every `remote sync` nonzero -> a superseded answer would trap sync forever.
//!
//! D candidates (chosen by the test author):
//! - After applying an answer, or finding its ask already answered/closed
//!   locally, sync sends machine-signed `DELETE /v1/answers/<machine>/<ask-id>.json`
//!   (2xx = done, 404 = already gone = done). It also sends
//!   `DELETE /v1/outbox/<machine>/<ask-id>.json` so list_asks stops showing
//!   the ask.
//! - A refused answer for an ask that is still OPEN is NOT deleted; sync
//!   stays nonzero (a real signal).
//! - A refused answer for an ask already answered locally is "superseded":
//!   reported once (output names the ask id and says "superseded"), acked
//!   (deleted), and does NOT make sync nonzero; later syncs are silent.
//! - A DELETE that fails (transport error / non-2xx, non-404) makes sync
//!   nonzero (unreachable / "ack"), the local state stays answered, and the
//!   next sync retries the delete.
//!
//! Relay file names: the answer file is `<ask-id>.json`, as in the R9 relay
//! tests.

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

use std::net::TcpListener;
use std::sync::{Arc, Mutex};

impl Case {
    fn answer_file(&self) -> PathBuf {
        self.relay
            .data
            .join("answers")
            .join(MACHINE)
            .join(format!("{ASK_ID}.json"))
    }

    fn rec(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.record).unwrap()).unwrap()
    }
}

/// publish, human answers Postgres, sync applies. Returns the case.
fn answered_case(tag: &str) -> Case {
    let c = Case::new(tag, true);
    assert_eq!(c.sync().code, 0, "initial publish");
    assert!(c.relay.published().exists(), "published at relay");
    c.submit(&c.human, "Postgres", "n-r9-first");
    assert!(c.answer_file().exists(), "relay holds the answer file");
    c
}

/// Harness sanity (expected GREEN now): the answer lands at the contracted path.
#[test]
fn a0_harness_sanity_answer_file_is_at_the_contracted_path() {
    let c = answered_case("r9-sanity");
    assert_eq!(c.status(), "open");
}

#[test]
fn a1_applied_answer_is_deleted_at_relay_with_its_outbox_and_sync_stays_clean() {
    let c = answered_case("r9-applied");
    let o = c.sync();
    assert_eq!(o.code, 0, "{}", o.both());
    let v = c.rec();
    assert_eq!(v["status"], "answered", "{}", o.both());
    assert_eq!(v["answer"], "Postgres");
    assert!(
        !c.answer_file().exists(),
        "applied answer must be acknowledged (deleted) at the relay: {}",
        o.both()
    );
    assert!(
        !c.relay.published().exists(),
        "answered ask's outbox file must be deleted at the relay: {}",
        o.both()
    );
    let (s, b) = c.relay.mcp("list_asks", json!({}));
    assert_eq!(s, 200, "{b}");
    assert!(!b.contains(ASK_ID), "list_asks still shows it: {b}");
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "next sync: {}", o2.both());
    assert!(
        !c.relay.published().exists(),
        "an answered ask must not be republished"
    );
}

#[test]
fn a2_superseded_answer_is_reported_once_acked_and_does_not_trap_sync() {
    let c = answered_case("r9-superseded");
    assert_eq!(c.sync().code, 0, "apply");
    assert_eq!(c.rec()["answer"], "Postgres");

    // The race: a replacement answer lands at the relay between the machine's
    // fetch/apply and its ack. The relay requires a published ask for
    // submit_answer (404 once the outbox file is acked away), so the second,
    // validly signed answer (different label, fresh nonce) is planted directly
    // at the contracted path.
    let pl = c.payload("SQLite", "n-r9-second");
    let sg = ssh_sign(&c.keys, &c.human, ANS_NS, &pl);
    std::fs::create_dir_all(c.answer_file().parent().unwrap()).unwrap();
    std::fs::write(
        c.answer_file(),
        serde_json::to_vec(&json!({"payload": pl, "signature": sg})).unwrap(),
    )
    .unwrap();
    assert!(
        c.answer_file().exists(),
        "relay holds the superseding answer"
    );

    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(
        o.code,
        0,
        "a superseded answer for an already-answered ask must not trap sync: {}",
        o.both()
    );
    assert!(
        lc(&o).contains("superseded") && o.both().contains(ASK_ID),
        "must be reported once, naming the ask and 'superseded': {}",
        o.both()
    );
    assert!(
        !c.answer_file().exists(),
        "superseded answer must be acked (deleted): {}",
        o.both()
    );
    let v = c.rec();
    assert_eq!(v["status"], "answered");
    assert_eq!(v["answer"], "Postgres", "the first answer stands");

    let o2 = c.sync();
    assert_eq!(o2.code, 0, "subsequent sync: {}", o2.both());
    assert!(
        !lc(&o2).contains("superseded"),
        "reported once, not again: {}",
        o2.both()
    );
}

#[test]
fn a3_refused_answer_for_a_still_open_ask_stays_and_keeps_sync_nonzero() {
    let c = Case::new("r9-open-refused", true);
    assert_eq!(c.sync().code, 0, "initial publish");
    let rogue = keygen(&c.keys, "rogue");
    c.submit(&rogue, "SQLite", "n-r9-forged");
    for i in 0..2 {
        let o = c.sync();
        not_usage_error(&o);
        assert_ne!(o.code, 0, "sync #{i} must stay nonzero: {}", o.both());
        assert!(lc(&o).contains("rejected"), "{}", o.both());
        assert!(
            c.answer_file().exists(),
            "an unacked refusal for an OPEN ask is a real signal and must stay (sync #{i})"
        );
        assert_eq!(c.status(), "open");
    }
}

/// Minimal fake relay: GET answers returns `files`; PUT 200; DELETE answers
/// 500. Records "METHOD path" lines.
fn fake_relay(files: Value) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            s.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let head_end;
            loop {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    head_end = None;
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    head_end = Some(p + 4);
                    break;
                }
            }
            let Some(he) = head_end else { continue };
            let head = String::from_utf8_lossy(&buf[..he]).into_owned();
            let clen: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap_or(0))
                })
                .unwrap_or(0);
            while buf.len() < he + clen {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let mut it = head.split_whitespace();
            let (m, p) = (
                it.next().unwrap_or("").to_owned(),
                it.next().unwrap_or("").to_owned(),
            );
            seen2.lock().unwrap().push(format!("{m} {p}"));
            let (code, body) = if m == "GET" && p.starts_with("/v1/answers/") {
                (200, json!({"files": files}).to_string())
            } else if m == "PUT" {
                (200, "{}".to_owned())
            } else {
                (500, "{\"error\":\"injected\"}".to_owned())
            };
            let resp = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    (port, seen)
}

#[test]
fn a4_delete_failure_makes_sync_nonzero_and_is_retried_next_time() {
    let c = answered_case("r9-delete-fails");
    let file: Value = serde_json::from_slice(&std::fs::read(c.answer_file()).unwrap()).unwrap();
    let (port, seen) = fake_relay(json!({ format!("{ASK_ID}.json"): file }));

    let o = c.sync_url(&format!("http://127.0.0.1:{port}"));
    not_usage_error(&o);
    assert_ne!(
        o.code,
        0,
        "an unacknowledged applied answer (DELETE failed) must not read as success: {}",
        o.both()
    );
    let v = c.rec();
    assert_eq!(
        v["status"],
        "answered",
        "apply is local and stands: {}",
        o.both()
    );
    assert_eq!(v["answer"], "Postgres");
    let del = format!("DELETE /v1/answers/{MACHINE}/{ASK_ID}.json");
    assert!(
        seen.lock().unwrap().iter().any(|l| *l == del),
        "sync must have attempted {del}; saw {:?}",
        seen.lock().unwrap()
    );
    assert!(
        c.answer_file().exists(),
        "the real relay was not told anything yet"
    );

    // Next time (healthy relay): the ask is already answered locally, the
    // answer is still at the relay -> acked now, sync clean.
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "retry: {}", o2.both());
    assert!(!c.answer_file().exists(), "retried delete: {}", o2.both());
    assert_eq!(c.rec()["answer"], "Postgres");
}
