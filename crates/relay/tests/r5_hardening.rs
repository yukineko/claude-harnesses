// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 03ed findings F1-F3 on the R5 relay (docs/specs/remote-coordination.md
//! R5). Written by an independent test author (CLAUDE.md 2(a)), RED first.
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

// ------------------------------------------------------------ (1) F1

/// Write `allowed_signers` = 6 comment lines, then `bad_line` as line 7, then
/// a valid line, and demand the relay refuses to start naming line 7.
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
        .stdout(Stdio::null())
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
            panic!("{label}: relay kept running with an invalid allowed_signers line; it must refuse to start");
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
    assert!(
        !status.success(),
        "{label}: exit must be nonzero, got {status:?}"
    );
    assert!(
        err.contains("line 7") || err.contains(":7:"),
        "{label}: stderr must name offending line 7 (`line 7` or `:7:`), got: {err:?}"
    );
}

#[test]
fn allowed_signers_line_without_namespaces_is_refused() {
    let rig = Rig::new();
    assert_refuses("no namespaces", &format!("machine-x {}", rig.human_pub));
}

#[test]
fn allowed_signers_line_with_both_namespaces_is_refused() {
    let rig = Rig::new();
    assert_refuses(
        "both namespaces",
        &format!("machine-x namespaces=\"{MNS},{HNS}\" {}", rig.human_pub),
    );
}

#[test]
fn allowed_signers_wildcard_namespace_is_refused() {
    let rig = Rig::new();
    assert_refuses(
        "wildcard *",
        &format!("machine-x namespaces=\"*\" {}", rig.human_pub),
    );
    assert_refuses(
        "wildcard prefix",
        &format!("machine-x namespaces=\"harness-*\" {}", rig.human_pub),
    );
}

#[test]
fn allowed_signers_cert_authority_is_refused() {
    let rig = Rig::new();
    assert_refuses(
        "cert-authority",
        &format!(
            "machine-x cert-authority,namespaces=\"{MNS}\" {}",
            rig.machine_pub
        ),
    );
}

#[test]
fn valid_allowed_signers_still_starts() {
    let mut rig = Rig::new();
    let content = format!("# machines\n\n{}", rig.valid_lines());
    std::fs::write(&rig.allowed, content).unwrap();
    rig.start(None);
    assert_ne!(rig.port, 0);
}

// ------------------------------------------------------------ (2) F3

#[test]
fn obs_fold_header_lines_are_rejected_and_store_nothing() {
    let mut rig = Rig::new();
    std::fs::write(&rig.allowed, rig.valid_lines()).unwrap();
    rig.start(None);
    let path = "/v1/outbox/machine-a/ask-fold.json";
    let body = ask_body("ask-fold");
    // The `(k, v)` pair is rendered as `k: v`, so a key starting with SP / HT
    // yields a header line starting with SP / HT (an obs-fold continuation).
    for lead in [" ", "\t"] {
        let mut h = rig.signed(
            "machine-a",
            &rig.machine_key,
            MNS,
            "PUT",
            path,
            body.as_bytes(),
        );
        h.push((format!("{lead}X-Folded"), "continuation".into()));
        let (st, resp) = rig.send("PUT", path, &h, body.as_bytes());
        assert_eq!(
            st, 400,
            "header line starting with {lead:?} must be 400, got {st}: {resp}"
        );
        assert_eq!(
            stored_files(&rig.data),
            Vec::<String>::new(),
            "an obs-fold request must store nothing"
        );
    }
    // Control: the same signed request without the fold is accepted.
    let h = rig.signed(
        "machine-a",
        &rig.machine_key,
        MNS,
        "PUT",
        path,
        body.as_bytes(),
    );
    let (st, resp) = rig.send("PUT", path, &h, body.as_bytes());
    assert!(
        (200..300).contains(&st),
        "control request failed: {st} {resp}"
    );
}

// ------------------------------------------------------------ (3) F2

/// Deterministic slowness: a PATH shim `ssh-keygen` that sleeps 2s and fails
/// when invoked for principal `slowprobe`, and otherwise execs the real one.
fn write_shim(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let shim = dir.join("ssh-keygen");
    std::fs::write(
        &shim,
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = \"slowprobe\" ]; then sleep 2; exit 1; fi\ndone\nexec /usr/bin/ssh-keygen \"$@\"\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn slow_verifications_do_not_stall_a_valid_request() {
    const N: usize = 20;
    const BOUND: Duration = Duration::from_secs(5);
    let mut rig = Rig::new();
    let keys = rig.root.path().join("keys");
    let kslow = keygen(&keys, "slowprobe");
    let content = format!(
        "{}slowprobe namespaces=\"{MNS}\" {}\n",
        rig.valid_lines(),
        pubkey(&kslow)
    );
    std::fs::write(&rig.allowed, content).unwrap();
    let shim_dir = rig.root.path().join("shim");
    write_shim(&shim_dir);
    rig.start(Some(&shim_dir));

    let path = "/v1/outbox/machine-a/ask-live.json";
    let body = ask_body("ask-live");
    let valid_headers = rig.signed(
        "machine-a",
        &rig.machine_key,
        MNS,
        "PUT",
        path,
        body.as_bytes(),
    );

    let (tx, rx) = mpsc::channel::<(u16, Duration)>();
    std::thread::scope(|s| {
        for _ in 0..N {
            s.spawn(|| {
                let h: Headers = vec![
                    ("X-Harness-Key-Id".into(), "slowprobe".into()),
                    ("X-Harness-Timestamp".into(), now().to_string()),
                    ("X-Harness-Nonce".into(), fresh_nonce()),
                    ("X-Harness-Signature".into(), "00".repeat(40)),
                ];
                // Outcome irrelevant (only the load matters); never panic here.
                let mut req = String::from(
                    "PUT /v1/outbox/slowprobe/x.json HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: 2\r\n",
                );
                for (k, v) in &h {
                    req.push_str(&format!("{k}: {v}\r\n"));
                }
                req.push_str("\r\n{}");
                if let Ok(mut c) = TcpStream::connect(("127.0.0.1", rig.port)) {
                    let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
                    let _ = c.write_all(req.as_bytes());
                    let mut sink = Vec::new();
                    let _ = c.read_to_end(&mut sink);
                }
            });
        }
        // Let the slow requests reach verification and queue up.
        std::thread::sleep(Duration::from_millis(700));
        let rig = &rig;
        let body = &body;
        let valid_headers = &valid_headers;
        s.spawn(move || {
            let t0 = Instant::now();
            let (st, _) = rig.send("PUT", path, valid_headers, body.as_bytes());
            let _ = tx.send((st, t0.elapsed()));
        });
        match rx.recv_timeout(BOUND) {
            Ok((st, took)) => {
                assert!(
                    (200..300).contains(&st),
                    "valid request must succeed, got {st}"
                );
                assert!(took < BOUND, "valid request took {took:?}");
            }
            Err(_) => panic!(
                "valid machine request did not complete within {BOUND:?} while {N} slow verifications were in flight (ssh-keygen verify serialises under the global lock)"
            ),
        }
    });
}
