// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 110b finding K2 on the relay (docs/specs/remote-coordination.md
//! R5 / §4.2 / §7 T1; the relay authenticates every request with
//! `ssh-keygen -Y verify`, exit status decides). Independent test author
//! (CLAUDE.md 2(a)), RED first.
//!
//! K2  `ssh_verify` in crates/relay/src/main.rs runs `Command::new("ssh-keygen")`
//!     through PATH, while harness-core `remote_sig` pins ssh-keygen to a fixed
//!     absolute-path list gated by `ssh_keygen_check` (root-owned chain). A fake
//!     `ssh-keygen` that always exits 0, placed first on the relay's PATH,
//!     therefore turns an INVALID signature into an authenticated request.
//!
//! Expected (fixed) behaviour: an invalid signature is rejected (401), nothing
//! is stored, and the PATH-planted fake is never executed.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MNS: &str = "harness-machine-v1@yukineko";
const HNS: &str = "harness-answer-v1@yukineko";

fn keygen(dir: &Path, name: &str) -> String {
    let key = dir.join(name);
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(st.success(), "ssh-keygen must be available to the test");
    let pubtext = std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap();
    let mut it = pubtext.split_whitespace();
    format!("{} {}", it.next().unwrap(), it.next().unwrap())
}

struct Relay {
    child: Child,
    port: u16,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(root: &Path, fake_dir: &Path) -> Relay {
    let keys = root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let mpub = keygen(&keys, "machine-a");
    let hpub = keygen(&keys, "human");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let allowed = root.join("allowed_signers");
    std::fs::write(
        &allowed,
        format!("machine-a namespaces=\"{MNS}\" {mpub}\nhuman namespaces=\"{HNS}\" {hpub}\n"),
    )
    .unwrap();
    let orig = std::env::var("PATH").unwrap_or_default();
    let mut child = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["serve", "--listen", "127.0.0.1:0", "--data-dir"])
        .arg(&data)
        .arg("--allowed-signers")
        .arg(&allowed)
        .env("PATH", format!("{}:{orig}", fake_dir.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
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
            let _ = child.kill();
            let _ = child.wait();
            panic!("relay printed no `listening` line within 10s");
        }
    };
    let port = line.rsplit(':').next().unwrap().trim().parse().unwrap();
    Relay { child, port }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn put_with_garbage_signature(port: u16, path: &str, body: &str) -> u16 {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let req = format!(
        "PUT {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\
         X-Harness-Key-Id: machine-a\r\nX-Harness-Timestamp: {ts}\r\n\
         X-Harness-Nonce: k2-nonce-{ts}\r\nX-Harness-Signature: {}\r\n\r\n{body}",
        body.len(),
        hex(b"this is not an ssh signature")
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    resp.split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

#[test]
fn k2_relay_does_not_run_ssh_keygen_found_on_path() {
    let root = tempfile::tempdir().unwrap();
    let fake_dir: PathBuf = root.path().join("fakebin");
    std::fs::create_dir_all(&fake_dir).unwrap();
    let marker = root.path().join("fake-was-run");
    let fake = fake_dir.join("ssh-keygen");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\ntouch '{}'\ncat >/dev/null\nexit 0\n",
            marker.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // Keys are generated with the real ssh-keygen BEFORE the fake is on PATH
    // (start() only prefixes PATH for the relay child).
    let relay = start(root.path(), &fake_dir);

    let path = "/v1/outbox/machine-a/ask-k2.json";
    let status = put_with_garbage_signature(relay.port, path, "{\"q\":\"k2\"}");

    let stored = root
        .path()
        .join("data/outbox-published/machine-a/ask-k2.json");
    assert!(
        !marker.exists(),
        "K2: relay executed the ssh-keygen found first on PATH ({})",
        fake.display()
    );
    assert_eq!(
        status, 401,
        "K2: an INVALID signature must be rejected with 401 (a PATH-planted ssh-keygen \
         that exits 0 must not authenticate it)"
    );
    assert!(
        !stored.exists(),
        "K2: nothing may be stored for a rejected request"
    );
}
