// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code)]
//! docs/specs/remote-coordination.md R7 (§6 read-only mirror, §9 R7, D9),
//! relay half. Written by an independent test author (CLAUDE.md 2(a)), RED
//! first. Harness copied from tests/r5_relay.rs (same R5 request auth).
//!
//! Contract pinned (D candidates, chosen by the test author):
//! - `PUT /v1/status/<machine>`: body = JSON snapshot, signed with the machine
//!   key (namespace harness-machine-v1@yukineko) like every R5 request. Only
//!   the machine itself may PUT its own status (path machine == Key-Id), and
//!   the body's `machine` field must equal the path machine; a non-JSON body
//!   is refused. Violations: 4xx, nothing stored. The human key cannot PUT.
//! - MCP `get_status` (human key only; machine keys get 401/403) returns the
//!   tool JSON `{"machines":[{machine, state, synced_at, age_secs, stale,
//!   snapshot}]}` with one entry per ENROLLED machine (allowed_signers
//!   principals in the machine namespace), so a machine that never synced is
//!   still listed.
//! - Fresh entry: `state:"ok"`, `stale:false`, `snapshot` = the PUT body
//!   verbatim, `synced_at` = the snapshot's own `synced_at`, `age_secs` =
//!   relay-clock seconds since the relay RECEIVED it (a machine cannot claim
//!   freshness by writing a future synced_at).
//! - Stale (age > `--status-stale-secs N`, default 900) or never synced:
//!   `state:"unknown"`, `stale:true`, `snapshot:null` (the old counts are NOT
//!   shown as if current, and never as 0 / []), `synced_at` = last T for a
//!   stale machine and `null` for a never-synced one.
//! - Relay flag `--status-stale-secs <N>` on `relay serve`.
//! Not pinned: storage layout of snapshots, exact 2xx code of the PUT.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MNS: &str = "harness-machine-v1@yukineko";
const HNS: &str = "harness-answer-v1@yukineko";
const HUMAN: &str = "human";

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

fn fresh_nonce() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("n-{}-{t}-{n}", std::process::id())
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

/// One signing identity.
struct Who {
    key: PathBuf,
    key_id: String,
    ns: &'static str,
}

type Headers = Vec<(String, String)>;

struct Relay {
    extra: Vec<String>,
    root: tempfile::TempDir,
    data: PathBuf,
    allowed: PathBuf,
    child: Option<Child>,
    port: u16,
    ma: Who,
    mb: Who,
    human: Who,
    rogue: Who,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Relay {
    fn new() -> Self {
        Self::new_with(&[])
    }

    fn new_with(extra: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let keys = root.path().join("keys");
        let ka = keygen(&keys, "machine-a");
        let kb = keygen(&keys, "machine-b");
        let kh = keygen(&keys, "human");
        let kr = keygen(&keys, "rogue");
        let allowed = root.path().join("allowed_signers");
        std::fs::write(
            &allowed,
            format!(
                "machine-a namespaces=\"{MNS}\" {}\nmachine-b namespaces=\"{MNS}\" {}\n{HUMAN} namespaces=\"{HNS}\" {}\n",
                pubkey(&ka),
                pubkey(&kb),
                pubkey(&kh)
            ),
        )
        .unwrap();
        let data = root.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let w = |k: PathBuf, id: &str, ns| Who {
            key: k,
            key_id: id.to_owned(),
            ns,
        };
        let mut r = Relay {
            root,
            data,
            allowed,
            child: None,
            extra: extra.iter().map(|s| (*s).to_owned()).collect(),
            port: 0,
            ma: w(ka, "machine-a", MNS),
            mb: w(kb, "machine-b", MNS),
            human: w(kh, HUMAN, HNS),
            rogue: w(kr, "machine-c", MNS),
        };
        r.start();
        r
    }

    fn start(&mut self) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_relay"))
            .args(["serve", "--listen", "127.0.0.1:0", "--data-dir"])
            .arg(&self.data)
            .arg("--allowed-signers")
            .arg(&self.allowed)
            .args(&self.extra)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn relay binary");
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
        let line = match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(l) => l,
            Err(_) => {
                let st = child.try_wait().ok().flatten();
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "relay printed no `listening 127.0.0.1:<port>` line within 10s (exit status: {st:?})"
                );
            }
        };
        self.port = line.rsplit(':').next().unwrap().trim().parse().unwrap();
        assert_ne!(self.port, 0, "relay must report the bound ephemeral port");
        self.child = Some(child);
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn restart(&mut self) {
        self.stop();
        self.start();
    }

    /// Sign (method, path, body) with explicit ts / nonce.
    fn headers(
        &self,
        who: &Who,
        method: &str,
        path: &str,
        body: &[u8],
        ts: i64,
        nonce: &str,
    ) -> Headers {
        let msg = format!("{method}\n{path}\n{}\n{ts}\n{nonce}\n", sha_hex(body));
        let sig = ssh_sign(self.root.path(), &who.key, who.ns, &msg);
        vec![
            ("X-Harness-Key-Id".into(), who.key_id.clone()),
            ("X-Harness-Timestamp".into(), ts.to_string()),
            ("X-Harness-Nonce".into(), nonce.to_owned()),
            ("X-Harness-Signature".into(), hex(sig.as_bytes())),
        ]
    }

    /// Raw HTTP/1.1 exchange; returns (status, body).
    fn send(&self, method: &str, path: &str, headers: &Headers, body: &[u8]) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect to relay");
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut raw = Vec::new();
        let _ = s.read_to_end(&mut raw);
        let text = String::from_utf8_lossy(&raw).into_owned();
        let status: u16 = text
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("no HTTP status line in response: {text:?}"));
        let body = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
        (status, body.to_owned())
    }

    /// A correctly signed, fresh request.
    fn req(&self, who: &Who, method: &str, path: &str, body: &[u8]) -> (u16, String) {
        let h = self.headers(who, method, path, body, now(), &fresh_nonce());
        self.send(method, path, &h, body)
    }

    fn publish(&self, who: &Who, machine: &str, ask_id: &str, q: &str) -> (u16, String) {
        let body = ask_json(machine, ask_id, q);
        self.req(
            who,
            "PUT",
            &format!("/v1/outbox/{machine}/{ask_id}.json"),
            body.as_bytes(),
        )
    }

    fn mcp(&self, who: &Who, name: &str, args: Value) -> (u16, String) {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":args}})
        .to_string();
        self.req(who, "POST", "/mcp", body.as_bytes())
    }

    fn published_file(&self, machine: &str, ask_id: &str) -> PathBuf {
        self.data
            .join("outbox-published")
            .join(machine)
            .join(format!("{ask_id}.json"))
    }

    fn answer_files(&self, machine: &str) -> Vec<PathBuf> {
        let d = self.data.join("answers").join(machine);
        match std::fs::read_dir(&d) {
            Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
            Err(_) => vec![],
        }
    }
}

fn ask_json(machine: &str, ask_id: &str, q: &str) -> String {
    json!({
        "ask_id": ask_id,
        "machine": machine,
        "question": q,
        "options": [{"label":"yes","description":"go"},{"label":"no","description":"stop"}],
        "question_fp": "f".repeat(64),
    })
    .to_string()
}

fn ok2xx(status: u16) -> bool {
    (200..300).contains(&status)
}

fn rejected(status: u16) -> bool {
    status == 401 || status == 403
}

/// Parse the JSON-RPC tool result text as JSON.
fn tool_json(body: &str) -> Value {
    let v: Value = serde_json::from_str(body).unwrap_or_else(|e| panic!("not JSON ({e}): {body}"));
    assert_eq!(v["jsonrpc"], "2.0", "JSON-RPC 2.0 envelope: {body}");
    let text = v["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no result.content[0].text: {body}"));
    serde_json::from_str(text).unwrap_or_else(|e| panic!("tool text not JSON ({e}): {text}"))
}

/// Everything stored by the relay, as relative paths (to assert "nothing stored").
fn stored_files(data: &Path) -> Vec<String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push(p.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = vec![];
    for sub in ["outbox-published", "answers"] {
        walk(data, &data.join(sub), &mut out);
    }
    out.sort();
    out
}

// ---------------------------------------------------------------- tests

fn snap(machine: &str, synced_at: i64) -> Value {
    json!({
        "machine": machine,
        "synced_at": synced_at,
        "tasks": {
            "pending_count": 2, "pending_titles": ["t1", "t2"],
            "in_progress_count": 1, "in_progress_titles": ["t3"],
        },
        "asks": {"open": 1},
        "wants": {"state": "known", "counts": {"captured": 3}},
    })
}

impl Relay {
    fn put_status(&self, who: &Who, machine: &str, body: &str) -> (u16, String) {
        self.req(
            who,
            "PUT",
            &format!("/v1/status/{machine}"),
            body.as_bytes(),
        )
    }

    fn get_status(&self) -> Vec<Value> {
        let (s, b) = self.mcp(&self.human, "get_status", json!({}));
        assert_eq!(s, 200, "get_status: {b}");
        let v = tool_json(&b);
        v["machines"]
            .as_array()
            .unwrap_or_else(|| panic!("machines must be an array: {v}"))
            .clone()
    }
}

fn entry<'a>(ms: &'a [Value], m: &str) -> &'a Value {
    ms.iter()
        .find(|e| e["machine"] == m)
        .unwrap_or_else(|| panic!("no entry for {m} in {ms:?}"))
}

#[test]
fn snapshot_is_stored_and_returned_by_get_status() {
    let r = Relay::new();
    let t = now();
    let body = snap("machine-a", t).to_string();
    let (s, b) = r.put_status(&r.ma, "machine-a", &body);
    assert!(ok2xx(s), "PUT status: {s} {b}");
    let ms = r.get_status();
    let a = entry(&ms, "machine-a");
    assert_eq!(a["state"], "ok", "{a}");
    assert_eq!(a["stale"], false, "{a}");
    assert_eq!(a["synced_at"], t, "{a}");
    assert_eq!(a["snapshot"], snap("machine-a", t), "verbatim: {a}");
    let age = a["age_secs"]
        .as_i64()
        .unwrap_or_else(|| panic!("age_secs: {a}"));
    assert!((0..60).contains(&age), "age_secs {age}");
}

#[test]
fn stale_machine_is_unknown_with_last_sync_time_not_zeros() {
    let r = Relay::new_with(&["--status-stale-secs", "2"]);
    let t = now();
    let (s, b) = r.put_status(&r.ma, "machine-a", &snap("machine-a", t).to_string());
    assert!(ok2xx(s), "{s} {b}");
    std::thread::sleep(Duration::from_secs(4));
    let ms = r.get_status();
    let a = entry(&ms, "machine-a");
    assert_eq!(a["state"], "unknown", "{a}");
    assert_eq!(a["stale"], true, "{a}");
    assert_eq!(a["synced_at"], t, "last sync time T must be shown: {a}");
    assert!(a["age_secs"].as_i64().unwrap_or(0) >= 2, "{a}");
    assert!(
        a["snapshot"].is_null(),
        "stale counts must not be shown as current, nor as 0/[]: {a}"
    );
}

#[test]
fn enrolled_but_never_synced_machine_is_listed_as_unknown() {
    let r = Relay::new();
    let (s, b) = r.put_status(&r.ma, "machine-a", &snap("machine-a", now()).to_string());
    assert!(ok2xx(s), "{s} {b}");
    let ms = r.get_status();
    assert!(!ms.is_empty(), "never an empty array");
    let bb = entry(&ms, "machine-b");
    assert_eq!(bb["state"], "unknown", "{bb}");
    assert_eq!(bb["stale"], true, "{bb}");
    assert!(bb["synced_at"].is_null(), "never synced: {bb}");
    assert!(bb["snapshot"].is_null(), "no zeros / empty: {bb}");
    assert!(
        ms.iter().all(|e| e["machine"] != "machine-c"),
        "unenrolled machines are not listed: {ms:?}"
    );
}

#[test]
fn nobody_synced_yet_still_lists_every_enrolled_machine_as_unknown() {
    let r = Relay::new();
    let ms = r.get_status();
    for m in ["machine-a", "machine-b"] {
        assert_eq!(entry(&ms, m)["state"], "unknown", "{ms:?}");
    }
}

#[test]
fn machine_cannot_put_another_machines_status_or_forge_the_body() {
    let r = Relay::new();
    let t = now();
    // A writes B's path.
    let (s, b) = r.put_status(&r.ma, "machine-b", &snap("machine-b", t).to_string());
    assert!(
        !ok2xx(s) && s >= 400,
        "A -> B path must be refused: {s} {b}"
    );
    // A writes its own path but claims to be B in the body.
    let (s, b) = r.put_status(&r.ma, "machine-a", &snap("machine-b", t).to_string());
    assert!(!ok2xx(s) && s >= 400, "body machine mismatch: {s} {b}");
    // Non-JSON body.
    let (s, b) = r.put_status(&r.ma, "machine-a", "not json");
    assert!(!ok2xx(s) && s >= 400, "non-JSON: {s} {b}");
    // Unenrolled key and the human key cannot PUT.
    let (s, _) = r.put_status(&r.rogue, "machine-c", &snap("machine-c", t).to_string());
    assert!(rejected(s), "rogue: {s}");
    let (s, _) = r.put_status(&r.human, "machine-a", &snap("machine-a", t).to_string());
    assert!(!ok2xx(s) && s >= 400, "human PUT: {s}");
    let ms = r.get_status();
    assert_eq!(entry(&ms, "machine-b")["state"], "unknown", "{ms:?}");
    assert_eq!(entry(&ms, "machine-a")["state"], "unknown", "{ms:?}");
}

#[test]
fn get_status_requires_the_human_key() {
    let r = Relay::new();
    let t = now();
    let (s, _) = r.put_status(&r.ma, "machine-a", &snap("machine-a", t).to_string());
    assert!(ok2xx(s));
    let (s, b) = r.mcp(&r.ma, "get_status", json!({}));
    assert!(rejected(s), "machine key on get_status: {s} {b}");
    assert!(!b.contains("pending_titles"), "no leak to machine key: {b}");
    let (s, b) = r.mcp(&r.rogue, "get_status", json!({}));
    assert!(rejected(s), "rogue: {s} {b}");
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"get_status","arguments":{}}})
    .to_string();
    let (s, _) = r.send("POST", "/mcp", &vec![], body.as_bytes());
    assert!(rejected(s), "unsigned: {s}");
}
