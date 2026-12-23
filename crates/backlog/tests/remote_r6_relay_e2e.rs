#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R6 (§4.2 request auth, §4.5, §5, §9 R4-R6,
//! §10 fail-closed): `backlog remote sync --relay URL`, end to end against the
//! REAL relay binary (crates/relay, R5) on 127.0.0.1. Written by an independent
//! test author (CLAUDE.md 2(a)), RED first. The R1 answer file / R4 outbox
//! contract is reused from tests/remote_r4_sync.rs; helpers are copied.
//!
//! CLI under test (D candidates, chosen by the test author):
//!
//! ```text
//! backlog remote sync --relay <URL>        # e.g. http://127.0.0.1:41234
//! ```
//!
//! - `--relay` is the alternative to `--transport-dir` (same publish / fetch /
//!   apply semantics as R4; only the transport differs). Plain `http://` URL
//!   (TLS is terminated by a reverse proxy in front of the relay, D-R5-b).
//! - Machine key (D-R6-a): `$HOME/.harness/remote/machine-key`, an unencrypted
//!   OpenSSH private key (next to `machine-id`, `trusted-keys`). The relay's
//!   allowed_signers lists its public half with principal = machine id and
//!   `namespaces="harness-machine-v1@yukineko"`.
//! - Every request is signed per §4.2 / the R5 contract: headers
//!   `X-Harness-Key-Id` (= first line of machine-id), `X-Harness-Timestamp`,
//!   `X-Harness-Nonce` (fresh per request), `X-Harness-Signature` (hex of the
//!   armored `ssh-keygen -Y sign -n harness-machine-v1@yukineko` output) over
//!   `METHOD\npath\nsha256hex(body)\nts\nnonce\n`.
//! - Publish: `PUT /v1/outbox/<machine>/<ask-id>.json` with the same JSON body
//!   R4 writes into `outbox-published/`. Fetch: `GET /v1/answers/<machine>` ->
//!   `{"files":{name: <R1 answer file>}}`; each file goes through the same
//!   in-process R1 verification as R4 (the relay is never trusted for answers).
//! - Failure vocabulary is R4's: relay down -> exit != 0, "unreachable" and
//!   "not published", outbox retained; a rejected answer -> "rejected", exit
//!   != 0, ask stays open. A missing machine key -> exit != 0, mentions
//!   "machine-key", nothing published (it must not fall back to unsigned).
//!
//! Test binary discovery (D-R6-b): backlog's tests only get
//! CARGO_BIN_EXE_backlog, so the test runs `cargo build -p relay --target-dir
//! <dir of the backlog test exe's profile dir's parent>` once and takes
//! `<profile dir>/relay`. Chosen over a workspace-level test crate because it
//! keeps the e2e test next to the code it pins and needs no new crate; the
//! cost is that the first run builds relay (a no-op when already built).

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

#[test]
fn e1_parked_ask_is_published_human_answers_next_sync_applies() {
    let c = Case::new("r6-e2e", true);

    // First sync: the open ask reaches the relay.
    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(o.code, 0, "first sync over the relay: {}", o.both());
    let pubd: Value = serde_json::from_slice(
        &std::fs::read(c.relay.published())
            .unwrap_or_else(|e| panic!("ask not published at the relay: {e}: {}", o.both())),
    )
    .unwrap();
    assert_eq!(pubd["question"], QUESTION);
    assert_eq!(pubd["question_fp"], fp(QUESTION, &OPTS));
    assert_eq!(c.status(), "open", "publishing alone does not answer");

    // The human sees it through MCP list_asks (human-signed request) ...
    let (s, b) = c.relay.mcp("list_asks", json!({}));
    assert_eq!(s, 200, "list_asks: {b}");
    assert!(
        b.contains(ASK_ID),
        "list_asks must show the published ask: {b}"
    );

    // ... answers it with the R1 answer key ...
    c.submit(&c.human, "Postgres", "n-e2e-good");
    assert_eq!(c.status(), "open", "the relay never answers by itself");

    // ... and the next sync fetches and applies it through R1.
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "second sync: {}", o2.both());
    let v: Value = serde_json::from_slice(&std::fs::read(&c.record).unwrap()).unwrap();
    assert_eq!(v["status"], "answered", "{}", o2.both());
    assert_eq!(v["answer"], "Postgres");
}

#[test]
fn e2_forged_answer_at_the_relay_is_not_applied_and_is_reported() {
    let c = Case::new("r6-forged", true);
    assert_eq!(c.sync().code, 0, "initial publish");

    // The relay stores whatever the (allowed) human-channel submits; here the
    // payload is signed by a key the machine does NOT trust (spec R5, third
    // clause: relay stored a forged answer, the machine must not apply it).
    let rogue = keygen(&c.keys, "rogue");
    c.submit(&rogue, "SQLite", "n-e2e-forged");

    let o = c.sync();
    not_usage_error(&o);
    assert_ne!(
        o.code,
        0,
        "a forged answer must not read as success: {}",
        o.both()
    );
    assert!(
        lc(&o).contains("rejected"),
        "the refusal must be reported: {}",
        o.both()
    );
    let v: Value = serde_json::from_slice(&std::fs::read(&c.record).unwrap()).unwrap();
    assert_eq!(
        v["status"],
        "open",
        "forged answer must not apply: {}",
        o.both()
    );
    assert!(v.get("answer").is_none() || v["answer"].is_null());
}

#[test]
fn e3_relay_down_is_unreachable_local_work_continues_restart_publishes() {
    let mut c = Case::new("r6-down", true);
    let port = c.relay.port;
    c.relay.stop();

    let o = c.sync();
    not_usage_error(&o);
    assert_ne!(o.code, 0, "relay down must not exit 0: {}", o.both());
    let l = lc(&o);
    assert!(
        l.contains("unreachable") && l.contains("not published"),
        "must say unreachable / not published: {}",
        o.both()
    );
    assert_eq!(c.status(), "open");

    // Outbox is retained locally (R4 layout: ~/.harness/remote/outbox).
    let mut pending = Vec::new();
    files_under(
        &c.f.home.join(".harness").join("remote").join("outbox"),
        &mut pending,
    );
    assert!(
        pending.iter().any(|p| p.to_string_lossy().contains(ASK_ID)
            || std::fs::read_to_string(p)
                .unwrap_or_default()
                .contains(ASK_ID)),
        "outbox must retain the unpublished ask: {pending:?}"
    );

    // Local work does not depend on the relay.
    let id = c.f.add("task while the relay is down");
    let n = c.f.run_env(
        &["next", "--claim"],
        &[("CLAUDE_CODE_SESSION_ID", "sess-r6-1111")],
    );
    assert_eq!(n.code, 0, "claim with the relay down: {}", n.both());
    assert!(!id.is_empty());

    // Relay comes back (same address, same data dir): the next sync publishes.
    c.relay.start(&format!("127.0.0.1:{port}"));
    let o2 = c.sync();
    assert_eq!(o2.code, 0, "sync after relay restart: {}", o2.both());
    assert!(
        c.relay.published().is_file(),
        "retained outbox must be published after restart: {}",
        o2.both()
    );
}

#[test]
fn e4_missing_machine_key_fails_closed_and_publishes_nothing() {
    let c = Case::new("r6-nokey", false);
    let o = c.sync();
    not_usage_error(&o);
    assert_ne!(o.code, 0, "no machine key must not exit 0: {}", o.both());
    assert!(
        lc(&o).contains("machine-key"),
        "must name the missing machine-key: {}",
        o.both()
    );
    assert!(
        !c.relay.published().exists(),
        "nothing published without a key"
    );
    assert_eq!(c.status(), "open");
}

/// Harness sanity (expected GREEN now): the test's own human-signed MCP call
/// and relay discovery work, so the e1-e4 REDs are attributable to
/// `backlog remote sync --relay` alone.
#[test]
fn e0_harness_sanity_human_signed_mcp_reaches_the_relay() {
    let c = Case::new("r6-sanity", true);
    let (s, b) = c.relay.mcp("list_asks", json!({}));
    assert_eq!(s, 200, "list_asks: {b}");
    assert!(b.contains("asks"), "{b}");
}
