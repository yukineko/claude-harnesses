// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! docs/specs/remote-coordination.md R9 (acknowledge): relay side. Written by
//! an independent test author (CLAUDE.md 2(a)), RED first. Helpers are copied
//! from tests/r5_relay.rs.
//!
//! Orchestrator D record 2026-12-22. The relay keeps one answer file per ask
//! (`answers/<machine>/<ask-id>.json`, a later submit replaces it). After the
//! machine applied an answer (or found its ask already answered) it
//! acknowledges it by deleting it.
//!
//! D candidates (chosen by the test author):
//! - `DELETE /v1/answers/<machine>/<ask-id>.json` and
//!   `DELETE /v1/outbox/<machine>/<ask-id>.json`, signed per §4.2 exactly like
//!   other requests (signed string `DELETE\n<path>\nsha256hex("")\nts\nnonce\n`,
//!   empty body).
//! - Only the machine whose principal == `<machine>` may delete: another
//!   enrolled machine's key -> 403, the human key -> 403, an unsigned or
//!   unenrolled request -> 401 (or 403 for unenrolled; rejected()).
//! - Success: 2xx and the file is gone from disk (removed atomically). A
//!   missing file -> 404 (the machine treats 404 as "already done").
//! - Deleting an outbox file makes `list_asks` stop showing that ask; deleting
//!   an answer makes `GET /v1/answers/<machine>` stop returning it.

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

// ---------------------------------------------------------------- tests

fn seed(r: &Relay) {
    assert!(ok2xx(r.publish(&r.ma, "machine-a", "ask-1", "q-a").0));
    let ans = json!({"payload": "p", "signature": "s"});
    let (s, b) = r.mcp(
        &r.human,
        "submit_answer",
        json!({"machine":"machine-a","ask_id":"ask-1","answer_file":ans}),
    );
    assert!(ok2xx(s), "seed submit: {s} {b}");
}

fn list_text(r: &Relay) -> String {
    let (s, b) = r.mcp(&r.human, "list_asks", json!({}));
    assert_eq!(s, 200, "list_asks: {b}");
    b
}

#[test]
fn seed_sanity_answer_is_stored_under_the_ask_id() {
    let r = Relay::new();
    seed(&r);
    let files = r.answer_files("machine-a");
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0].file_name().unwrap(), "ask-1.json");
    assert!(r.published_file("machine-a", "ask-1").exists());
}

#[test]
fn machine_deletes_its_own_answer() {
    let r = Relay::new();
    seed(&r);
    let (s, b) = r.req(&r.ma, "DELETE", "/v1/answers/machine-a/ask-1.json", b"");
    assert!(ok2xx(s), "DELETE own answer: {s} {b}");
    assert!(
        r.answer_files("machine-a").is_empty(),
        "answer file removed"
    );
    let (s, b) = r.req(&r.ma, "GET", "/v1/answers/machine-a", b"");
    assert_eq!(s, 200, "{b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(v["files"], json!({}), "fetch no longer returns it: {b}");
    // The outbox file is untouched by an answer delete.
    assert!(r.published_file("machine-a", "ask-1").exists());
}

#[test]
fn machine_deletes_its_own_outbox_file_and_list_asks_forgets_it() {
    let r = Relay::new();
    seed(&r);
    assert!(list_text(&r).contains("ask-1"));
    let (s, b) = r.req(&r.ma, "DELETE", "/v1/outbox/machine-a/ask-1.json", b"");
    assert!(ok2xx(s), "DELETE own outbox: {s} {b}");
    assert!(!r.published_file("machine-a", "ask-1").exists());
    assert!(
        !list_text(&r).contains("ask-1"),
        "list_asks must stop showing a deleted ask"
    );
}

#[test]
fn deleting_another_machines_files_is_403_and_removes_nothing() {
    let r = Relay::new();
    seed(&r);
    for p in [
        "/v1/answers/machine-a/ask-1.json",
        "/v1/outbox/machine-a/ask-1.json",
    ] {
        let (s, b) = r.req(&r.mb, "DELETE", p, b"");
        assert_eq!(s, 403, "machine-b deleting {p}: {s} {b}");
    }
    assert_eq!(r.answer_files("machine-a").len(), 1);
    assert!(r.published_file("machine-a", "ask-1").exists());
}

#[test]
fn human_key_cannot_delete() {
    let r = Relay::new();
    seed(&r);
    for p in [
        "/v1/answers/machine-a/ask-1.json",
        "/v1/outbox/machine-a/ask-1.json",
    ] {
        let (s, b) = r.req(&r.human, "DELETE", p, b"");
        assert_eq!(s, 403, "human deleting {p}: {s} {b}");
    }
    assert_eq!(r.answer_files("machine-a").len(), 1);
    assert!(r.published_file("machine-a", "ask-1").exists());
}

#[test]
fn unsigned_delete_is_401_and_removes_nothing() {
    let r = Relay::new();
    seed(&r);
    for p in [
        "/v1/answers/machine-a/ask-1.json",
        "/v1/outbox/machine-a/ask-1.json",
    ] {
        let (s, b) = r.send("DELETE", p, &vec![], b"");
        assert_eq!(s, 401, "unsigned DELETE {p}: {s} {b}");
    }
    assert_eq!(r.answer_files("machine-a").len(), 1);
    assert!(r.published_file("machine-a", "ask-1").exists());
}

#[test]
fn deleting_a_missing_file_is_404() {
    let r = Relay::new();
    seed(&r);
    for p in [
        "/v1/answers/machine-a/ask-nope.json",
        "/v1/outbox/machine-a/ask-nope.json",
    ] {
        let (s, b) = r.req(&r.ma, "DELETE", p, b"");
        assert_eq!(s, 404, "DELETE missing {p}: {s} {b}");
    }
    // Second delete of an already-deleted file is 404 too (idempotent ack).
    let p = "/v1/answers/machine-a/ask-1.json";
    assert!(ok2xx(r.req(&r.ma, "DELETE", p, b"").0));
    let (s, b) = r.req(&r.ma, "DELETE", p, b"");
    assert_eq!(s, 404, "second DELETE: {s} {b}");
}

#[test]
fn a_later_submit_replaces_the_answer_file_for_the_ask() {
    let r = Relay::new();
    seed(&r);
    let second = json!({"payload": "p2", "signature": "s2"});
    let (s, b) = r.mcp(
        &r.human,
        "submit_answer",
        json!({"machine":"machine-a","ask_id":"ask-1","answer_file":second}),
    );
    assert!(ok2xx(s), "a later submit must replace, not 409: {s} {b}");
    let files = r.answer_files("machine-a");
    assert_eq!(files.len(), 1, "{files:?}");
    let stored: Value = serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
    assert_eq!(stored, second);
}
