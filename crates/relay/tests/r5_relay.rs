// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md R5 (§4.2 request auth, §4.5, §7 T1/T5/T9,
//! §8 D4, §9 R5, §11.1): the minimal relay server. Written by an independent
//! test author (CLAUDE.md 2(a)), RED first. The only non-test files this
//! commit adds under crates/relay are a manifest and an EMPTY `fn main() {}`
//! stub, present solely so `CARGO_BIN_EXE_relay` exists. They implement no
//! behaviour.
//!
//! Protocol contract the tests pin down (spec gaps filled by the test author;
//! D candidates, recorded in the commit body):
//!
//! Binary / process
//! - `relay serve --listen 127.0.0.1:0 --data-dir <D> --allowed-signers <F>`.
//!   Plain HTTP/1.1 on the given address (TLS is terminated by a reverse
//!   proxy on the VPS; the relay binds localhost). First stdout line, flushed:
//!   `listening 127.0.0.1:<port>`.
//! - `<F>` is an OpenSSH `allowed_signers` file. Principal = machine id for
//!   machine keys (`namespaces="harness-machine-v1@yukineko"`); the human
//!   answer key has any principal with `namespaces="harness-answer-v1@yukineko"`.
//!   The relay's list is reachability only (§4.1), never trust for answers.
//! - Storage under `<D>` is exactly the R4 transport layout:
//!   `<D>/outbox-published/<machine>/<ask-id>.json` (the PUT body, verbatim)
//!   and `<D>/answers/<machine>/<name>.json` (one R1 answer file each,
//!   verbatim JSON `{"payload","signature"}`), so `backlog remote sync
//!   --transport-dir` can read the same shape. Survives restart.
//!
//! Request auth (§4.2), every request, no exceptions
//! - Headers `X-Harness-Key-Id` (principal), `X-Harness-Timestamp` (unix s),
//!   `X-Harness-Nonce` (unique), `X-Harness-Signature` (hex of the armored
//!   `ssh-keygen -Y sign` output).
//! - Signed message (UTF-8): `<METHOD>\n<path>\n<sha256 hex of body>\n<ts>\n<nonce>\n`.
//!   Namespace: machines sign with `harness-machine-v1@yukineko`, the human
//!   with `harness-answer-v1@yukineko`.
//! - Reject (HTTP 401 or 403, nothing stored): missing headers, signature that
//!   does not verify (wrong key, tampered body, other path, wrong namespace),
//!   |now - ts| > 300 s, a nonce already seen (durable across restart), a key
//!   not in allowed_signers. 403 exactly for authenticated-but-not-allowed.
//!
//! Endpoints
//! - `PUT /v1/outbox/<machine>/<ask-id>.json` (machine key whose principal ==
//!   `<machine>`; else 403): 2xx, stores the body verbatim.
//! - `GET /v1/answers/<machine>` (machine key whose principal == `<machine>`;
//!   else 403): 200 `{"files": {"<name>.json": <answer file JSON>, ...}}`;
//!   empty means `{"files":{}}` (an explicit, authenticated empty set).
//! - `POST /mcp` (human key only; a machine key gets 403): JSON-RPC 2.0.
//!   `tools/list` names `list_asks` and `submit_answer`. `tools/call`
//!   `list_asks` {} -> result.content[0].text = JSON `{"asks":[<published ask
//!   JSON>...]}` (each carries `machine` and `ask_id`, stamped by the relay
//!   from the path). `submit_answer` {machine, ask_id, answer_file} stores
//!   `answer_file` opaquely (no signature / payload check, §4.3 is the
//!   machine's job).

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

#[test]
fn unsigned_requests_are_rejected_and_store_nothing() {
    let r = Relay::new();
    let body = ask_json("machine-a", "ask-1", "q");
    let (s, _) = r.send(
        "PUT",
        "/v1/outbox/machine-a/ask-1.json",
        &Vec::new(),
        body.as_bytes(),
    );
    assert!(rejected(s), "unsigned publish must be 401/403, got {s}");
    let (s, _) = r.send("GET", "/v1/answers/machine-a", &Vec::new(), b"");
    assert!(rejected(s), "unsigned fetch must be 401/403, got {s}");
    let rpc = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"list_asks","arguments":{}}})
    .to_string();
    let (s, _) = r.send("POST", "/mcp", &Vec::new(), rpc.as_bytes());
    assert!(rejected(s), "unsigned MCP must be 401/403, got {s}");
    assert_eq!(
        stored_files(&r.data),
        Vec::<String>::new(),
        "nothing stored"
    );
}

#[test]
fn bad_signatures_are_rejected_and_store_nothing() {
    let r = Relay::new();
    let path = "/v1/outbox/machine-a/ask-1.json";
    let body = ask_json("machine-a", "ask-1", "q");

    // (a) enrolled principal name, but signed by a different (un-enrolled) key.
    let imposter = Who {
        key: r.rogue.key.clone(),
        key_id: "machine-a".into(),
        ns: MNS,
    };
    let h = r.headers(
        &imposter,
        "PUT",
        path,
        body.as_bytes(),
        now(),
        &fresh_nonce(),
    );
    let (s, _) = r.send("PUT", path, &h, body.as_bytes());
    assert!(rejected(s), "wrong key for principal: got {s}");

    // (b) body tampered after signing.
    let h = r.headers(&r.ma, "PUT", path, body.as_bytes(), now(), &fresh_nonce());
    let tampered = ask_json("machine-a", "ask-1", "EVIL");
    let (s, _) = r.send("PUT", path, &h, tampered.as_bytes());
    assert!(rejected(s), "tampered body: got {s}");

    // (c) signature for another path replayed on this one.
    let h = r.headers(
        &r.ma,
        "PUT",
        "/v1/outbox/machine-a/other.json",
        body.as_bytes(),
        now(),
        &fresh_nonce(),
    );
    let (s, _) = r.send("PUT", path, &h, body.as_bytes());
    assert!(rejected(s), "signature bound to another path: got {s}");

    // (d) valid key, wrong namespace (human namespace used by a machine key).
    let wrong_ns = Who {
        key: r.ma.key.clone(),
        key_id: "machine-a".into(),
        ns: HNS,
    };
    let h = r.headers(
        &wrong_ns,
        "PUT",
        path,
        body.as_bytes(),
        now(),
        &fresh_nonce(),
    );
    let (s, _) = r.send("PUT", path, &h, body.as_bytes());
    assert!(rejected(s), "wrong namespace: got {s}");

    // (e) garbage signature bytes.
    let mut h = r.headers(&r.ma, "PUT", path, body.as_bytes(), now(), &fresh_nonce());
    for kv in h.iter_mut() {
        if kv.0 == "X-Harness-Signature" {
            kv.1 = hex(b"not a signature");
        }
    }
    let (s, _) = r.send("PUT", path, &h, body.as_bytes());
    assert!(rejected(s), "garbage signature: got {s}");

    assert_eq!(
        stored_files(&r.data),
        Vec::<String>::new(),
        "nothing stored"
    );
}

#[test]
fn timestamps_outside_the_window_are_rejected() {
    let r = Relay::new();
    for (ask, skew) in [("old", -3600_i64), ("future", 3600)] {
        let path = format!("/v1/outbox/machine-a/{ask}.json");
        let body = ask_json("machine-a", ask, "q");
        let h = r.headers(
            &r.ma,
            "PUT",
            &path,
            body.as_bytes(),
            now() + skew,
            &fresh_nonce(),
        );
        let (s, _) = r.send("PUT", &path, &h, body.as_bytes());
        assert!(rejected(s), "ts skew {skew}s must be rejected, got {s}");
        assert!(!r.published_file("machine-a", ask).exists(), "{ask} stored");
    }
    // Positive control: a slightly-off but in-window ts is accepted, so the
    // rejections above are about the window and not about everything failing.
    let path = "/v1/outbox/machine-a/near.json";
    let body = ask_json("machine-a", "near", "q");
    let h = r.headers(
        &r.ma,
        "PUT",
        path,
        body.as_bytes(),
        now() - 5,
        &fresh_nonce(),
    );
    let (s, b) = r.send("PUT", path, &h, body.as_bytes());
    assert!(ok2xx(s), "in-window request must succeed, got {s}: {b}");
    assert!(r.published_file("machine-a", "near").exists());
}

#[test]
fn reused_nonce_is_rejected() {
    let r = Relay::new();
    let path = "/v1/outbox/machine-a/ask-1.json";
    let body = ask_json("machine-a", "ask-1", "first");
    let nonce = fresh_nonce();
    let h = r.headers(&r.ma, "PUT", path, body.as_bytes(), now(), &nonce);
    let (s, b) = r.send("PUT", path, &h, body.as_bytes());
    assert!(ok2xx(s), "first use of a nonce must succeed, got {s}: {b}");

    // Byte-identical replay.
    let (s, _) = r.send("PUT", path, &h, body.as_bytes());
    assert!(rejected(s), "replayed request must be 401/403, got {s}");

    // Same nonce, fresh signature, different content (a forged "new" request
    // reusing a seen nonce).
    let path2 = "/v1/outbox/machine-a/ask-2.json";
    let body2 = ask_json("machine-a", "ask-2", "second");
    let h2 = r.headers(&r.ma, "PUT", path2, body2.as_bytes(), now(), &nonce);
    let (s, _) = r.send("PUT", path2, &h2, body2.as_bytes());
    assert!(rejected(s), "reused nonce with new signature: got {s}");
    assert!(
        !r.published_file("machine-a", "ask-2").exists(),
        "ask-2 stored"
    );
}

#[test]
fn unenrolled_key_is_rejected_and_stores_nothing() {
    let r = Relay::new();
    // A rogue key under its own, un-enrolled id.
    let (s, _) = r.publish(&r.rogue, "machine-c", "ask-1", "q");
    assert!(rejected(s), "un-enrolled key must be 401/403, got {s}");
    let (s, _) = r.req(&r.rogue, "GET", "/v1/answers/machine-c", b"");
    assert!(rejected(s), "un-enrolled fetch: got {s}");
    // ...and as the human principal.
    let imposter = Who {
        key: r.rogue.key.clone(),
        key_id: HUMAN.into(),
        ns: HNS,
    };
    let (s, _) = r.mcp(&imposter, "list_asks", json!({}));
    assert!(rejected(s), "rogue key posing as human: got {s}");
    assert_eq!(
        stored_files(&r.data),
        Vec::<String>::new(),
        "nothing stored"
    );
}

#[test]
fn machine_publishes_and_fetches_only_its_own() {
    let r = Relay::new();
    let (s, b) = r.publish(&r.ma, "machine-a", "ask-1", "deploy?");
    assert!(ok2xx(s), "publish: {s} {b}");
    let on_disk: Value =
        serde_json::from_slice(&std::fs::read(r.published_file("machine-a", "ask-1")).unwrap())
            .unwrap();
    assert_eq!(on_disk["question"], "deploy?");
    assert_eq!(on_disk["ask_id"], "ask-1");

    // machine-a may not publish into machine-b's namespace.
    let (s, _) = r.publish(&r.ma, "machine-b", "stolen", "q");
    assert_eq!(s, 403, "cross-machine publish must be 403");
    assert!(!r.published_file("machine-b", "stolen").exists());

    // The human answers machine-a's ask.
    let answer_file = json!({"payload": "answer-v1\nask-id: ask-1\n", "signature": "SIG-A"});
    let (s, b) = r.mcp(
        &r.human,
        "submit_answer",
        json!({"machine":"machine-a","ask_id":"ask-1","answer_file":answer_file}),
    );
    assert!(ok2xx(s), "submit_answer: {s} {b}");

    // machine-a sees it; machine-b cannot read machine-a's answers; machine-b
    // sees an explicit empty set for itself.
    let (s, b) = r.req(&r.ma, "GET", "/v1/answers/machine-a", b"");
    assert_eq!(s, 200, "own fetch: {b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    let files = v["files"].as_object().unwrap();
    assert_eq!(files.len(), 1, "exactly one answer file: {b}");
    assert_eq!(files.values().next().unwrap(), &answer_file);

    let (s, _) = r.req(&r.mb, "GET", "/v1/answers/machine-a", b"");
    assert_eq!(s, 403, "machine-b reading machine-a's answers must be 403");
    let (s, b) = r.req(&r.ma, "GET", "/v1/answers/machine-b", b"");
    assert_eq!(
        s, 403,
        "machine-a reading machine-b's answers must be 403: {b}"
    );
    let (s, b) = r.req(&r.mb, "GET", "/v1/answers/machine-b", b"");
    assert_eq!(s, 200, "own (empty) fetch: {b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(
        v["files"],
        json!({}),
        "explicit empty set, not an error/absence"
    );

    // A machine key cannot use the human tools.
    let before = stored_files(&r.data);
    let (s, _) = r.mcp(&r.ma, "list_asks", json!({}));
    assert_eq!(s, 403, "machine key calling list_asks must be 403");
    let (s, _) = r.mcp(
        &r.ma,
        "submit_answer",
        json!({"machine":"machine-a","ask_id":"ask-1",
               "answer_file":{"payload":"self-answer","signature":"x"}}),
    );
    assert_eq!(s, 403, "machine key calling submit_answer must be 403");
    assert_eq!(
        stored_files(&r.data),
        before,
        "machine self-answer stored nothing"
    );
}

#[test]
fn human_lists_asks_and_submits_answers_opaquely() {
    let r = Relay::new();
    assert!(ok2xx(r.publish(&r.ma, "machine-a", "ask-1", "q-a").0));
    assert!(ok2xx(r.publish(&r.mb, "machine-b", "ask-9", "q-b").0));

    // tools/list advertises both tools.
    let body = json!({"jsonrpc":"2.0","id":7,"method":"tools/list"}).to_string();
    let (s, b) = r.req(&r.human, "POST", "/mcp", body.as_bytes());
    assert_eq!(s, 200, "tools/list: {b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    let names: Vec<&str> = v["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"list_asks"), "tools: {names:?}");
    assert!(names.contains(&"submit_answer"), "tools: {names:?}");

    // list_asks returns both machines' asks.
    let (s, b) = r.mcp(&r.human, "list_asks", json!({}));
    assert_eq!(s, 200, "list_asks: {b}");
    let asks = tool_json(&b)["asks"].as_array().unwrap().clone();
    let find = |m: &str, id: &str| {
        asks.iter()
            .find(|a| a["machine"] == m && a["ask_id"] == id)
            .unwrap_or_else(|| panic!("ask {m}/{id} missing from {asks:?}"))
            .clone()
    };
    assert_eq!(find("machine-a", "ask-1")["question"], "q-a");
    assert_eq!(find("machine-b", "ask-9")["question"], "q-b");
    assert_eq!(asks.len(), 2);

    // submit_answer stores whatever it is given: garbage payload + signature
    // are accepted (the machine's R1 verification is the only judge).
    let junk = json!({"payload": "totally not answer-v1", "signature": "not-a-signature"});
    let (s, b) = r.mcp(
        &r.human,
        "submit_answer",
        json!({"machine":"machine-a","ask_id":"ask-1","answer_file":junk}),
    );
    assert!(
        ok2xx(s),
        "relay must store the file without judging it: {s} {b}"
    );
    let files = r.answer_files("machine-a");
    assert_eq!(files.len(), 1, "one stored answer file: {files:?}");
    assert_eq!(files[0].extension().unwrap(), "json");
    let stored: Value = serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
    assert_eq!(
        stored, junk,
        "answer file stored verbatim (R1 answer-file shape)"
    );
    assert!(
        r.answer_files("machine-b").is_empty(),
        "other machine untouched"
    );
}

#[test]
fn restart_preserves_data_and_nonce_history() {
    let mut r = Relay::new();
    assert!(ok2xx(r.publish(&r.ma, "machine-a", "ask-1", "q").0));
    let answer_file = json!({"payload": "p", "signature": "s"});
    let (s, b) = r.mcp(
        &r.human,
        "submit_answer",
        json!({"machine":"machine-a","ask_id":"ask-1","answer_file":answer_file}),
    );
    assert!(ok2xx(s), "{s} {b}");

    // A request we will try to replay after the restart.
    let path = "/v1/outbox/machine-a/ask-2.json";
    let body = ask_json("machine-a", "ask-2", "q2");
    let h = r.headers(&r.ma, "PUT", path, body.as_bytes(), now(), &fresh_nonce());
    let (s, b) = r.send("PUT", path, &h, body.as_bytes());
    assert!(ok2xx(s), "{s} {b}");

    r.restart();

    let (s, b) = r.mcp(&r.human, "list_asks", json!({}));
    assert_eq!(s, 200, "{b}");
    let asks = tool_json(&b)["asks"].as_array().unwrap().clone();
    assert_eq!(asks.len(), 2, "both asks survive a restart: {asks:?}");
    let (s, b) = r.req(&r.ma, "GET", "/v1/answers/machine-a", b"");
    assert_eq!(s, 200, "{b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(
        v["files"].as_object().unwrap().len(),
        1,
        "answer survives: {b}"
    );

    // Nonce history is durable: replaying the pre-restart request is refused.
    let (s, _) = r.send("PUT", path, &h, body.as_bytes());
    assert!(rejected(s), "replay after restart must be 401/403, got {s}");
}

#[test]
fn path_traversal_in_ids_is_refused() {
    let r = Relay::new();
    for p in [
        "/v1/outbox/machine-a/../../evil.json",
        "/v1/outbox/machine-a/..%2F..%2Fevil.json",
        "/v1/outbox/machine-a/%2e%2e%2fevil.json",
    ] {
        let body = ask_json("machine-a", "x", "q");
        let (s, _) = r.req(&r.ma, "PUT", p, body.as_bytes());
        assert!(
            (400..500).contains(&s),
            "traversal path {p} must be a 4xx refusal, got {s}"
        );
    }
    // Nothing named evil.json anywhere under the sandbox, and nothing stored.
    fn has(d: &Path) -> bool {
        std::fs::read_dir(d)
            .map(|rd| {
                rd.map(|e| e.unwrap().path()).any(|p| {
                    if p.is_dir() {
                        has(&p)
                    } else {
                        p.ends_with("evil.json")
                    }
                })
            })
            .unwrap_or(false)
    }
    assert!(!has(r.root.path()), "a traversal write landed on disk");
    assert_eq!(stored_files(&r.data), Vec::<String>::new());
}
