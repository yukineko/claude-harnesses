#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md D-R5-b / D-R6-c, review 0078 F9:
//! `backlog remote sync --relay` over https. Written by an independent test
//! author (CLAUDE.md 2(a)), RED first. Helpers are copied from
//! tests/remote_r6_relay_e2e.rs.
//!
//! Contract under test (orchestrator decision D):
//! - `https://` is spoken by invoking the system `curl` (no TLS crate):
//!   `--proto =https`, no redirects, max-time, CA verification ON, never `-k`.
//!   A curl failure / missing curl is a failed (not published) sync that names
//!   curl.
//! - `--relay-ca FILE` pins a CA bundle (curl `--cacert`).
//! - `http://` to a NON-loopback host is REFUSED, before any connect, unless
//!   `--allow-insecure-http` is given (message names that flag). `http://`
//!   to 127.0.0.1 / localhost stays allowed (tests, SSH tunnels).
//!
//! The https e2e cases put a python3 `ssl` TLS terminator (forwarder to the
//! real relay binary on 127.0.0.1) in front of the relay, with a throwaway
//! CA + server cert made by `openssl` in a temp dir. They SKIP (with a message
//! on stderr) only when openssl / python3 ssl / curl are unavailable.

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

// ---------------------------------------------------------------- helpers

/// Python TLS terminator: listens on 127.0.0.1:0 (prints the port), wraps each
/// connection in TLS and pipes it to the plain relay on 127.0.0.1:<up>.
const TLS_PROXY_PY: &str = r#"
import socket, ssl, sys, threading
cert, key, up = sys.argv[1], sys.argv[2], int(sys.argv[3])
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(cert, key)
ls = socket.socket()
ls.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
ls.bind(("127.0.0.1", 0))
ls.listen(16)
print(ls.getsockname()[1], flush=True)
def pipe(a, b):
    try:
        while True:
            d = a.recv(65536)
            if not d:
                break
            b.sendall(d)
    except Exception:
        pass
    try:
        b.shutdown(socket.SHUT_WR)
    except Exception:
        pass
def handle(c):
    try:
        s = ctx.wrap_socket(c, server_side=True)
        u = socket.create_connection(("127.0.0.1", up))
    except Exception:
        c.close()
        return
    t = threading.Thread(target=pipe, args=(s, u), daemon=True)
    t.start()
    pipe(u, s)
    t.join()
    s.close()
    u.close()
while True:
    c, _ = ls.accept()
    threading.Thread(target=handle, args=(c,), daemon=True).start()
"#;

struct TlsProxy {
    child: Child,
    port: u16,
}

impl Drop for TlsProxy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn tool_ok(prog: &str, args: &[&str]) -> bool {
    Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// None = everything needed is available; Some(reason) = skip.
fn tls_unavailable() -> Option<String> {
    if !tool_ok("openssl", &["version"]) {
        return Some("openssl not available".into());
    }
    if !tool_ok("python3", &["-c", "import ssl"]) {
        return Some("python3 ssl module not available".into());
    }
    if !tool_ok("curl", &["--version"]) {
        return Some("curl not available".into());
    }
    None
}

fn run_ok(prog: &str, args: &[&str], cwd: &Path) {
    let st = Command::new(prog)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap_or_else(|e| panic!("spawn {prog}: {e}"));
    assert!(st.success(), "{prog} {args:?} failed");
}

/// Self-signed CA: returns (ca.pem, ca.key) under `dir`.
fn gen_ca(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    std::fs::create_dir_all(dir).unwrap();
    let pem = format!("{name}.pem");
    let key = format!("{name}.key");
    run_ok(
        "openssl",
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            &key,
            "-out",
            &pem,
            "-subj",
            &format!("/CN={name}"),
            "-days",
            "2",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
        ],
        dir,
    );
    (dir.join(pem), dir.join(key))
}

/// Server cert for localhost / 127.0.0.1 signed by the CA: (cert, key).
fn gen_server(dir: &Path, ca: &(PathBuf, PathBuf)) -> (PathBuf, PathBuf) {
    std::fs::write(
        dir.join("ext.cnf"),
        "subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\n",
    )
    .unwrap();
    run_ok(
        "openssl",
        &[
            "req",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "srv.key",
            "-out",
            "srv.csr",
            "-subj",
            "/CN=localhost",
        ],
        dir,
    );
    run_ok(
        "openssl",
        &[
            "x509",
            "-req",
            "-in",
            "srv.csr",
            "-CA",
            ca.0.to_str().unwrap(),
            "-CAkey",
            ca.1.to_str().unwrap(),
            "-CAcreateserial",
            "-out",
            "srv.pem",
            "-days",
            "2",
            "-extfile",
            "ext.cnf",
        ],
        dir,
    );
    (dir.join("srv.pem"), dir.join("srv.key"))
}

fn start_tls_proxy(dir: &Path, cert: &Path, key: &Path, upstream: u16) -> TlsProxy {
    let script = dir.join("tls_proxy.py");
    std::fs::write(&script, TLS_PROXY_PY).unwrap();
    let mut child = Command::new("python3")
        .arg("-I")
        .arg(&script)
        .arg(cert)
        .arg(key)
        .arg(upstream.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn python3 tls proxy");
    let out = child.stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(out).read_line(&mut line).unwrap();
    let port: u16 = line
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("tls proxy did not print a port: {line:?}"));
    TlsProxy { child, port }
}

fn outbox_has_ask(c: &Case) -> bool {
    let mut pending = Vec::new();
    files_under(
        &c.f.home.join(".harness").join("remote").join("outbox"),
        &mut pending,
    );
    pending.iter().any(|p| {
        p.to_string_lossy().contains(ASK_ID)
            || std::fs::read_to_string(p)
                .unwrap_or_default()
                .contains(ASK_ID)
    })
}

// ------------------------------------------------------------------ tests

/// (1) plain http to a non-loopback host is refused BEFORE connecting.
#[test]
fn h1_plain_http_to_non_loopback_is_refused_before_connect() {
    let c = Case::new("r6-h1", true);
    let t0 = std::time::Instant::now();
    let o = c.sync_url("http://192.0.2.1:9");
    let took = t0.elapsed();
    not_usage_error(&o);
    assert_ne!(o.code, 0, "must not exit 0: {}", o.both());
    assert!(
        lc(&o).contains("--allow-insecure-http"),
        "refusal must name --allow-insecure-http: {}",
        o.both()
    );
    assert!(
        took < Duration::from_secs(5),
        "refusal must happen before any connect attempt (took {took:?}): {}",
        o.both()
    );
    assert!(outbox_has_ask(&c), "outbox must keep the ask");
    assert!(!c.relay.published().exists(), "nothing may be sent");
    assert_eq!(c.status(), "open");
}

/// (2) `--allow-insecure-http` lifts the refusal: the failure is then the
/// ordinary "unreachable" (.invalid never resolves, so this is quick).
#[test]
fn h2_allow_insecure_http_lifts_the_refusal() {
    let c = Case::new("r6-h2", true);
    let o = c.f.run_env(
        &[
            "remote",
            "sync",
            "--relay",
            "http://relay.invalid:9",
            "--allow-insecure-http",
        ],
        &[],
    );
    not_usage_error(&o);
    assert_ne!(
        o.code,
        0,
        "unresolvable relay must not exit 0: {}",
        o.both()
    );
    let l = lc(&o);
    assert!(
        l.contains("unreachable"),
        "must say unreachable: {}",
        o.both()
    );
    assert!(
        !l.contains("refus"),
        "the insecure-http refusal must be lifted by the flag: {}",
        o.both()
    );
    assert!(outbox_has_ask(&c), "outbox must keep the ask");
    assert_eq!(c.status(), "open");
}

/// (3) https end to end through a TLS terminator, CA pinned with --relay-ca.
#[test]
fn h3_https_e2e_with_pinned_ca_publishes_and_applies() {
    if let Some(why) = tls_unavailable() {
        eprintln!("SKIP h3_https_e2e: {why}");
        return;
    }
    let c = Case::new("r6-h3", true);
    let tdir = c.f.home.join("tls");
    let ca = gen_ca(&tdir, "ca");
    let (cert, key) = gen_server(&tdir, &ca);
    let proxy = start_tls_proxy(&tdir, &cert, &key, c.relay.port);
    let url = format!("https://localhost:{}", proxy.port);
    let cafile = ca.0.to_str().unwrap().to_owned();
    let sync = || {
        c.f.run_env(
            &["remote", "sync", "--relay", &url, "--relay-ca", &cafile],
            &[],
        )
    };

    let o = sync();
    not_usage_error(&o);
    assert_eq!(o.code, 0, "first sync over https: {}", o.both());
    let pubd: Value = serde_json::from_slice(
        &std::fs::read(c.relay.published())
            .unwrap_or_else(|e| panic!("ask not published at the relay: {e}: {}", o.both())),
    )
    .unwrap();
    assert_eq!(pubd["question"], QUESTION);
    assert_eq!(c.status(), "open", "publishing alone does not answer");

    c.submit(&c.human, "Postgres", "n-https-good");
    assert_eq!(c.status(), "open", "the relay never answers by itself");

    let o2 = sync();
    assert_eq!(o2.code, 0, "second sync over https: {}", o2.both());
    let v: Value = serde_json::from_slice(&std::fs::read(&c.record).unwrap()).unwrap();
    assert_eq!(v["status"], "answered", "{}", o2.both());
    assert_eq!(v["answer"], "Postgres");
}

/// (4) a server cert not signed by the pinned CA fails closed.
#[test]
fn h4_https_with_a_cert_not_signed_by_the_given_ca_fails_closed() {
    if let Some(why) = tls_unavailable() {
        eprintln!("SKIP h4_https_untrusted: {why}");
        return;
    }
    let c = Case::new("r6-h4", true);
    let tdir = c.f.home.join("tls");
    let real_ca = gen_ca(&tdir, "ca");
    let (cert, key) = gen_server(&tdir, &real_ca);
    let other_dir = c.f.home.join("tls-other");
    let (other_ca_pem, _) = gen_ca(&other_dir, "other");
    let proxy = start_tls_proxy(&tdir, &cert, &key, c.relay.port);
    let url = format!("https://localhost:{}", proxy.port);

    let o = c.f.run_env(
        &[
            "remote",
            "sync",
            "--relay",
            &url,
            "--relay-ca",
            other_ca_pem.to_str().unwrap(),
        ],
        &[],
    );
    not_usage_error(&o);
    assert_ne!(o.code, 0, "untrusted cert must not exit 0: {}", o.both());
    assert!(
        !c.relay.published().exists(),
        "nothing may be published over an unverified TLS connection: {}",
        o.both()
    );
    assert!(outbox_has_ask(&c), "outbox must keep the ask");
    assert_eq!(c.status(), "open");
}

/// (5) curl missing from PATH: fail closed, name curl, send nothing.
#[test]
fn h5_curl_missing_fails_closed_naming_curl() {
    let c = Case::new("r6-h5", true);
    // A PATH holding only what backlog needs besides curl (git, ssh-keygen,
    // sh), symlinked one by one so curl's own directory is not on PATH.
    let bin = c.f.home.join("nocurl-bin");
    std::fs::create_dir_all(&bin).unwrap();
    for tool in ["git", "ssh-keygen", "sh"] {
        for d in std::env::var("PATH").unwrap_or_default().split(':') {
            let p = Path::new(d).join(tool);
            if p.is_file() {
                std::os::unix::fs::symlink(&p, bin.join(tool)).unwrap();
                break;
            }
        }
    }
    let url = format!("https://localhost:{}", c.relay.port);
    let o = c.f.run_env(
        &["remote", "sync", "--relay", &url],
        &[("PATH", bin.to_str().unwrap())],
    );
    not_usage_error(&o);
    assert_ne!(o.code, 0, "missing curl must not exit 0: {}", o.both());
    assert!(
        lc(&o).contains("curl"),
        "failure must name curl: {}",
        o.both()
    );
    assert!(
        !c.relay.published().exists(),
        "nothing may be sent without curl: {}",
        o.both()
    );
    assert!(outbox_has_ask(&c), "outbox must keep the ask");
    assert_eq!(c.status(), "open");
}
