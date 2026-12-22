// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code)]
//! Review 7545 F1 on the R5 relay: `validate_allowed` checks only namespaces=,
//! never the principal field, so a wildcard/list principal enrols a key for
//! any `-I` identity. Written by an independent test author (CLAUDE.md 2(a)),
//! RED first. (Helpers copied from r5_hardening.rs; the rest of its doc follows.)
//! Original header: review 03ed findings F1-F3 (docs/specs/remote-coordination.md
//! R5).
//!
//! F1  The relay does not validate `allowed_signers`: a line with no
//!     `namespaces=` option, or one carrying BOTH namespaces, grants the human
//!     role on /mcp. The relay must refuse to start (nonzero exit, stderr
//!     naming the offending 1-based line number) instead.
//! F2  `ssh-keygen -Y verify` runs inside the global lock with no child
//!     timeout, so a handful of requests whose verification is slow stall every
//!     other request. A valid request must still complete while many are in
//!     flight.
//! F3  obs-fold header lines (leading SP / HT) are accepted. They must be
//!     refused (400) and store nothing.
//!
//! Spec gaps filled by the test author (D candidates): the stderr message
//! must contain `line N` or `:N:` for the offending line N; the refusal must
//! happen before the relay prints its `listening` line.

use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MNS: &str = "harness-machine-v1@yukineko";
const HNS: &str = "harness-answer-v1@yukineko";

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
    format!("h-{}-{t}-{n}", std::process::id())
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

type Headers = Vec<(String, String)>;

/// A relay under test: its own temp root, keys and allowed_signers.
struct Rig {
    root: tempfile::TempDir,
    data: PathBuf,
    allowed: PathBuf,
    child: Option<Child>,
    port: u16,
    machine_key: PathBuf,
    machine_pub: String,
    human_pub: String,
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Rig {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let keys = root.path().join("keys");
        let km = keygen(&keys, "machine-a");
        let kh = keygen(&keys, "human");
        let data = root.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let allowed = root.path().join("allowed_signers");
        let machine_pub = pubkey(&km);
        let human_pub = pubkey(&kh);
        Rig {
            root,
            data,
            allowed,
            child: None,
            port: 0,
            machine_key: km,
            machine_pub,
            human_pub,
        }
    }

    fn valid_lines(&self) -> String {
        format!(
            "machine-a namespaces=\"{MNS}\" {}\nhuman namespaces=\"{HNS}\" {}\n",
            self.machine_pub, self.human_pub
        )
    }

    fn command(&self, path_prefix: Option<&Path>) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_relay"));
        c.args(["serve", "--listen", "127.0.0.1:0", "--data-dir"])
            .arg(&self.data)
            .arg("--allowed-signers")
            .arg(&self.allowed)
            .stdin(Stdio::null());
        if let Some(p) = path_prefix {
            let orig = std::env::var("PATH").unwrap_or_default();
            c.env("PATH", format!("{}:{orig}", p.display()));
        }
        c
    }

    /// Start and wait for `listening`; panics if it does not.
    fn start(&mut self, path_prefix: Option<&Path>) {
        let mut child = self
            .command(path_prefix)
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
                panic!("relay printed no `listening` line within 10s (exit status: {st:?})");
            }
        };
        self.port = line.rsplit(':').next().unwrap().trim().parse().unwrap();
        self.child = Some(child);
    }

    fn signed(
        &self,
        key_id: &str,
        key: &Path,
        ns: &str,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Headers {
        let (ts, nonce) = (now(), fresh_nonce());
        let msg = format!("{method}\n{path}\n{}\n{ts}\n{nonce}\n", sha_hex(body));
        let sig = ssh_sign(self.root.path(), key, ns, &msg);
        vec![
            ("X-Harness-Key-Id".into(), key_id.to_owned()),
            ("X-Harness-Timestamp".into(), ts.to_string()),
            ("X-Harness-Nonce".into(), nonce),
            ("X-Harness-Signature".into(), hex(sig.as_bytes())),
        ]
    }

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
}

fn ask_body(ask_id: &str) -> String {
    json!({"ask_id": ask_id, "machine": "machine-a", "question": "q?"}).to_string()
}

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

// ------------------------------------------------------------ F1 (review 7545)

/// Write `allowed_signers` = 6 comment lines, then `bad_line` as line 7, then
/// the valid lines, and demand the relay refuses to start naming line 7
/// before it prints `listening`.
fn assert_refuses(label: &str, bad_line: &str) {
    let rig = Rig::new();
    let mut content = String::new();
    for i in 1..=6 {
        content.push_str(&format!("# comment {i}\n"));
    }
    content.push_str(bad_line);
    content.push('\n');
    content.push_str(&rig.valid_lines());
    std::fs::write(&rig.allowed, content).unwrap();

    let mut child = rig
        .command(None)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn relay binary");
    let deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{label}: relay still running 8s after start; it must refuse a bad allowed_signers line");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert!(
        !out.contains("listening"),
        "{label}: refusal must precede `listening`, stdout: {out:?}"
    );
    assert!(
        !status.success(),
        "{label}: exit must be nonzero, got {status:?}"
    );
    assert!(
        err.contains("line 7") || err.contains(":7:"),
        "{label}: stderr must name offending line 7 (`line 7` or `:7:`), got: {err:?}"
    );
}

fn bad_principal(label: &str, principal: &str) {
    let rig = Rig::new();
    assert_refuses(
        label,
        &format!("{principal} namespaces=\"{MNS}\" {}", rig.machine_pub),
    );
}

#[test]
fn principal_star_is_refused() {
    bad_principal("*", "*");
}

#[test]
fn principal_prefix_glob_is_refused() {
    bad_principal("m*", "m*");
}

#[test]
fn principal_question_glob_is_refused() {
    bad_principal("?1", "?1");
}

#[test]
fn principal_star_with_negation_is_refused() {
    bad_principal("*,!x", "*,!x");
}

#[test]
fn principal_list_is_refused() {
    bad_principal("m1,m2", "m1,m2");
}

#[test]
fn principal_quoted_star_is_refused() {
    bad_principal("\"*\"", "\"*\"");
}

#[test]
fn principal_quoted_list_is_refused() {
    bad_principal("\"m1,m2\"", "\"m1,m2\"");
}

#[test]
fn principal_negation_is_refused() {
    bad_principal("!m1", "!m1");
}

#[test]
fn principal_with_slash_is_refused() {
    bad_principal("m/1", "m/1");
}

#[test]
fn principal_with_leading_dot_is_refused() {
    bad_principal(".m1", ".m1");
}

#[test]
fn principal_longer_than_128_is_refused() {
    let long = "a".repeat(129);
    bad_principal("129 chars", &long);
}

#[test]
fn single_valid_principal_still_starts() {
    let mut rig = Rig::new();
    let extra = keygen(&rig.root.path().join("keys"), "machine-b");
    let content = format!(
        "{}machine-b.x_1 namespaces=\"{MNS}\" {}\n",
        rig.valid_lines(),
        pubkey(&extra)
    );
    std::fs::write(&rig.allowed, content).unwrap();
    rig.start(None);
}

#[test]
fn machine_key_cannot_read_another_machines_answers() {
    let mut rig = Rig::new();
    let kb = keygen(&rig.root.path().join("keys"), "victim");
    let content = format!(
        "{}victim namespaces=\"{MNS}\" {}\n",
        rig.valid_lines(),
        pubkey(&kb)
    );
    std::fs::write(&rig.allowed, content).unwrap();
    rig.start(None);

    let path = "/v1/answers/victim";
    let h = rig.signed("machine-a", &rig.machine_key, MNS, "GET", path, b"");
    let (st, body) = rig.send("GET", path, &h, b"");
    assert_eq!(st, 403, "machine-a reading victim's answers: {body}");

    // Impersonation: machine-a's key presented under the victim's key id.
    let h = rig.signed("victim", &rig.machine_key, MNS, "GET", path, b"");
    let (st, body) = rig.send("GET", path, &h, b"");
    assert!(
        st == 401 || st == 403,
        "machine-a key as `victim` must be rejected, got {st}: {body}"
    );
}
