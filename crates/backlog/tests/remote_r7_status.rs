#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code)]
//! docs/specs/remote-coordination.md R7 (§6, §9 R7, D9), backlog half: each
//! `backlog remote sync --relay URL` also publishes a status snapshot, e2e
//! against the REAL relay binary. Written by an independent test author
//! (CLAUDE.md 2(a)), RED first. Harness copied from tests/remote_r6_relay_e2e.rs.
//! The relay-side contract is pinned in crates/relay/tests/r7_status.rs.
//!
//! Contract pinned (D candidates, chosen by the test author):
//! - After the R4/R6 publish/fetch/apply steps, sync does
//!   `PUT /v1/status/<machine-id>` (machine-signed like every request) with a
//!   JSON snapshot `{machine, synced_at (unix s),
//!   tasks:{pending_count, pending_titles, in_progress_count,
//!   in_progress_titles}, asks:{open}, wants:{state:"known", counts:{<status>:n}}
//!   | {state:"unknown"} }`. in_progress = tasks.toml rows with status
//!   `claimed`; asks.open = open ask records under $HOME/.backlog/asks.
//! - wants come from `.backlog/wants.toml` of the checkout. Missing or
//!   unreadable file -> `wants:{"state":"unknown"}` with NO `counts` key (never
//!   0, never {}). The snapshot is still published and sync still exits 0.
//! - Snapshot PUT failure (relay refuses / 5xx): sync exits NONZERO and names
//!   the status snapshot on stderr/stdout, but answer application (R6) has
//!   already happened and is not blocked (D9: the mirror is display-only).
//! - Read back through the relay MCP `get_status` with the human key.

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

/// 127.0.0.1-only forwarding proxy that answers 500 to `/v1/status/*` and
/// forwards everything else to the real relay (so answers still flow).
fn proxy_failing_status(upstream: u16) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for conn in l.incoming().map_while(Result::ok) {
            std::thread::spawn(move || {
                let mut c = conn;
                c.set_read_timeout(Some(Duration::from_secs(10))).ok();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let head_end = loop {
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break p + 4;
                    }
                    match c.read(&mut tmp) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let clen: usize = head
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap_or(0))
                    })
                    .unwrap_or(0);
                while buf.len() < head_end + clen {
                    match c.read(&mut tmp) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                if path.starts_with("/v1/status/") {
                    let _ = c.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                }
                let mut fwd = String::new();
                for (i, line) in head.trim_end().split("\r\n").enumerate() {
                    if i > 0 && line.to_lowercase().starts_with("connection:") {
                        continue;
                    }
                    fwd.push_str(line);
                    fwd.push_str("\r\n");
                }
                fwd.push_str("Connection: close\r\n\r\n");
                let mut up = TcpStream::connect(("127.0.0.1", upstream)).unwrap();
                up.write_all(fwd.as_bytes()).unwrap();
                up.write_all(&buf[head_end..]).unwrap();
                let mut resp = Vec::new();
                let _ = up.read_to_end(&mut resp);
                let _ = c.write_all(&resp);
            });
        }
    });
    port
}

fn plant_wants(c: &Case, body: &str) {
    let p = c.f.repo.join(".backlog").join("wants.toml");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn machine_status(c: &Case) -> Value {
    let (s, b) = c.relay.mcp("get_status", json!({}));
    assert_eq!(s, 200, "get_status: {b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    let text = v["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no tool text: {b}"));
    let t: Value = serde_json::from_str(text).unwrap();
    t["machines"]
        .as_array()
        .unwrap_or_else(|| panic!("machines array: {t}"))
        .iter()
        .find(|e| e["machine"] == MACHINE)
        .unwrap_or_else(|| panic!("no entry for {MACHINE}: {t}"))
        .clone()
}

#[test]
fn p1_sync_publishes_a_snapshot_whose_counts_match_the_local_queue() {
    let c = Case::new("r7-p1", true);
    // Claim through the real path so the row holds a live lease (backlog never
    // stores `claimed`; it is derived from the claim ledger).
    c.f.add("running gamma");
    let cl = c.f.run(&["next", "--claim"]);
    assert_eq!(cl.code, 0, "claim: {}", cl.both());
    c.f.add("pending alpha");
    c.f.add("pending beta");
    plant_wants(
        &c,
        "[[want]]\nid = \"w1\"\ntitle = \"a\"\nstatus = \"captured\"\ncaptured_at = 1\n\n\
         [[want]]\nid = \"w2\"\ntitle = \"b\"\nstatus = \"ready\"\ncaptured_at = 2\n",
    );
    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(o.code, 0, "sync: {}", o.both());
    let e = machine_status(&c);
    assert_eq!(e["state"], "ok", "{e}");
    let s = &e["snapshot"];
    assert_eq!(s["machine"], MACHINE, "{s}");
    let t = s["synced_at"]
        .as_i64()
        .unwrap_or_else(|| panic!("synced_at: {s}"));
    assert!((now() - t).abs() < 120, "synced_at is the sync time: {s}");
    assert_eq!(s["tasks"]["pending_count"], 2, "{s}");
    let mut titles: Vec<String> = s["tasks"]["pending_titles"]
        .as_array()
        .unwrap_or_else(|| panic!("pending_titles: {s}"))
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    titles.sort();
    assert_eq!(titles, vec!["pending alpha", "pending beta"], "{s}");
    assert_eq!(s["tasks"]["in_progress_count"], 1, "{s}");
    assert_eq!(
        s["tasks"]["in_progress_titles"],
        json!(["running gamma"]),
        "{s}"
    );
    assert_eq!(s["asks"]["open"], 1, "the planted open ask: {s}");
    assert_eq!(s["wants"]["state"], "known", "{s}");
    assert_eq!(s["wants"]["counts"]["captured"], 1, "{s}");
    assert_eq!(s["wants"]["counts"]["ready"], 1, "{s}");
}

#[test]
fn p2_unreadable_wants_toml_is_unknown_not_zero() {
    let c = Case::new("r7-p2", true);
    plant_wants(&c, "this is [[ not toml");
    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(o.code, 0, "sync still publishes: {}", o.both());
    let w = machine_status(&c)["snapshot"]["wants"].clone();
    assert_eq!(w["state"], "unknown", "{w}");
    assert!(
        w.get("counts").is_none(),
        "no counts (not 0, not {{}}): {w}"
    );
}

#[test]
fn p3_missing_wants_toml_is_unknown_not_zero() {
    let c = Case::new("r7-p3", true);
    let o = c.sync();
    not_usage_error(&o);
    assert_eq!(o.code, 0, "{}", o.both());
    let w = machine_status(&c)["snapshot"]["wants"].clone();
    assert_eq!(w["state"], "unknown", "{w}");
    assert!(w.get("counts").is_none(), "{w}");
}

#[test]
fn p4_snapshot_failure_is_nonzero_but_does_not_block_answer_application() {
    let c = Case::new("r7-p4", true);
    // Publish the ask and let the human answer (direct to the relay).
    let o = c.sync();
    assert_eq!(o.code, 0, "first sync: {}", o.both());
    c.submit(&c.human, "Postgres", "n-r7-p4");
    // Sync through a proxy that fails every /v1/status/* request.
    let port = proxy_failing_status(c.relay.port);
    let o2 = c.sync_url(&format!("http://127.0.0.1:{port}"));
    not_usage_error(&o2);
    assert_ne!(
        o2.code,
        0,
        "snapshot failure must not look clean: {}",
        o2.both()
    );
    assert!(
        lc(&o2).contains("status") || lc(&o2).contains("snapshot"),
        "names the failed snapshot: {}",
        o2.both()
    );
    let v: Value = serde_json::from_slice(&std::fs::read(&c.record).unwrap()).unwrap();
    assert_eq!(
        v["status"],
        "answered",
        "answer still applied: {}",
        o2.both()
    );
    assert_eq!(v["answer"], "Postgres");
}
