#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
//! Minimal relay server for remote ask coordination
//! (docs/specs/remote-coordination.md R5, §4.2, §7 T1/T5/T9).
//!
//! `relay serve --listen ADDR --data-dir D --allowed-signers F`
//!
//! Plain HTTP/1.1 (TLS is terminated by a reverse proxy, D-R5-b). Every
//! request is authenticated by an `ssh-keygen -Y verify` signature over
//! `<METHOD>\n<target>\n<sha256(body)>\n<ts>\n<nonce>\n`; the exit status of
//! ssh-keygen decides. Timestamp window: +-300 s. Nonces are recorded durably
//! under `D/nonces` with `create_new` (atomic, survives restart) only after the
//! signature verified. Any condition that cannot be determined is a rejection
//! and nothing is stored.
//!
//! Storage (R4 transport layout):
//! - `D/outbox-published/<machine>/<ask-id>.json` the PUT body, verbatim
//! - `D/answers/<machine>/<ask-id>.json` the submitted answer file, verbatim
//!   JSON, never judged here (the machine's R1 is the only verifier)
//!
//! Roles: a machine key (namespace `harness-machine-v1@yukineko`, principal =
//! machine id) may touch only its own outbox and answers; the human key
//! (namespace `harness-answer-v1@yukineko`) may only call the MCP tools.

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MACHINE_NS: &str = "harness-machine-v1@yukineko";
const HUMAN_NS: &str = "harness-answer-v1@yukineko";
/// Accepted |now - timestamp| in seconds.
const WINDOW_SECS: i64 = 300;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 64;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_DEADLINE: Duration = Duration::from_secs(30);

struct Config {
    data: PathBuf,
    allowed: PathBuf,
    /// Seconds after which a status snapshot (age from relay receipt) is stale.
    status_stale_secs: u64,
}

struct Resp {
    status: u16,
    body: String,
}

fn resp(status: u16, body: impl Into<String>) -> Resp {
    Resp {
        status,
        body: body.into(),
    }
}

fn err(status: u16, msg: &str) -> Resp {
    resp(status, json!({ "error": msg }).to_string())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("serve") {
        eprintln!("usage: relay serve --listen ADDR --data-dir D --allowed-signers F");
        std::process::exit(2);
    }
    let (mut listen, mut data, mut allowed, mut stale) = (None, None, None, None);
    let mut it = args.iter().skip(1);
    while let Some(flag) = it.next() {
        let slot = match flag.as_str() {
            "--listen" => &mut listen,
            "--data-dir" => &mut data,
            "--allowed-signers" => &mut allowed,
            "--status-stale-secs" => &mut stale,
            other => {
                eprintln!("relay: unknown argument {other}");
                std::process::exit(2);
            }
        };
        match it.next() {
            Some(v) => *slot = Some(v.clone()),
            None => {
                eprintln!("relay: {flag} needs a value");
                std::process::exit(2);
            }
        }
    }
    let (Some(listen), Some(data), Some(allowed)) = (listen, data, allowed) else {
        eprintln!("usage: relay serve --listen ADDR --data-dir D --allowed-signers F");
        std::process::exit(2);
    };
    let status_stale_secs = match stale.as_deref().map(str::parse::<u64>) {
        None => 900,
        Some(Ok(n)) if n > 0 => n,
        Some(_) => {
            eprintln!("relay: --status-stale-secs must be a positive integer");
            std::process::exit(2);
        }
    };
    let cfg = Arc::new(Config {
        data: PathBuf::from(data),
        allowed: PathBuf::from(allowed),
        status_stale_secs,
    });
    if let Err(e) = run(&listen, cfg) {
        eprintln!("relay: {e}");
        std::process::exit(1);
    }
}

/// Split on whitespace outside double quotes (allowed_signers syntax).
fn split_fields(line: &str) -> Vec<&str> {
    let (mut out, mut start, mut quoted) = (Vec::new(), None, false);
    for (i, c) in line.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if let Some(s) = start.take() {
                out.push(&line[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&line[s..]);
    }
    out
}

/// Every non-comment line must scope its key to exactly one of the two
/// namespaces (no wildcard, no list, no cert-authority). A line that cannot
/// be classified is an error: the relay refuses to start.
fn check_allowed_line(line: &str) -> Result<(), String> {
    parse_allowed_line(line).map(|_| ())
}

/// Validate one allowed_signers line; returns (principal, namespace).
fn parse_allowed_line(line: &str) -> Result<(String, String), String> {
    let fields = split_fields(line);
    // The principal must be exactly one literal id (no glob, list, negation).
    let principal = fields.first().copied().unwrap_or("");
    let principal = principal
        .strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .unwrap_or(principal);
    if !valid_id(principal) {
        return Err("principal must be a single id of [A-Za-z0-9._-]".into());
    }
    let opts = match fields.get(1) {
        Some(f) if ["ssh-", "ecdsa-", "sk-"].iter().any(|p| f.starts_with(p)) => "",
        Some(f) => f,
        None => return Err("too few fields".into()),
    };
    let mut ns: Vec<&str> = Vec::new();
    let (mut start, mut quoted) = (0, false);
    let mut parts = Vec::new();
    for (i, c) in opts.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                parts.push(&opts[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&opts[start..]);
    for p in parts {
        let (name, val) = p.split_once('=').unwrap_or((p, ""));
        if name.eq_ignore_ascii_case("cert-authority") {
            return Err("cert-authority is not allowed".into());
        }
        if name.eq_ignore_ascii_case("namespaces") {
            ns.push(val);
        }
    }
    match ns.as_slice() {
        [v] if matches!(v.trim_matches('"'), MACHINE_NS | HUMAN_NS) => {
            Ok((principal.to_owned(), v.trim_matches('"').to_owned()))
        }
        [] => Err("no namespaces= option".into()),
        _ => Err("namespaces= must be exactly one of the two harness namespaces".into()),
    }
}

fn validate_allowed(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("allowed-signers: {e}"))?;
    for (i, l) in text.lines().enumerate() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        check_allowed_line(t).map_err(|e| format!("allowed-signers: line {}: {e}", i + 1))?;
    }
    Ok(())
}

fn run(listen: &str, cfg: Arc<Config>) -> Result<(), String> {
    validate_allowed(&cfg.allowed)?;
    for sub in ["tmp", "nonces", "outbox-published", "answers", "status"] {
        fs::create_dir_all(cfg.data.join(sub)).map_err(|e| format!("create {sub}: {e}"))?;
    }
    prune_nonces(&cfg.data.join("nonces"));
    let listener = TcpListener::bind(listen).map_err(|e| format!("bind {listen}: {e}"))?;
    let local = listener.local_addr().map_err(|e| format!("addr: {e}"))?;
    println!("listening {local}");
    std::io::stdout()
        .flush()
        .map_err(|e| format!("flush: {e}"))?;

    let lock = Arc::new(Mutex::new(()));
    let inflight = Arc::new(AtomicUsize::new(0));
    for conn in listener.incoming() {
        let Ok(mut stream) = conn else { continue };
        if inflight.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            inflight.fetch_sub(1, Ordering::SeqCst);
            let _ = write_resp(&mut stream, &err(503, "busy"));
            continue;
        }
        let (cfg, lock, inflight) = (cfg.clone(), lock.clone(), inflight.clone());
        std::thread::spawn(move || {
            handle_conn(stream, &cfg, &lock);
            inflight.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

fn now_secs() -> Option<i64> {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(d.as_secs()).ok()
}

fn now_millis() -> Option<i64> {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(d.as_millis()).ok()
}

/// Nonces older than 2x the window can never be replayed (the timestamp check
/// rejects them first), so they are safe to drop. Unreadable entries are kept.
fn prune_nonces(dir: &Path) {
    let (Some(now), Ok(rd)) = (now_secs(), fs::read_dir(dir)) else {
        return;
    };
    for entry in rd {
        // An unreadable entry is KEPT (the restrictive side: the nonce stays
        // recorded). Pruning is only space reclamation, never a verdict.
        let p = match entry {
            Ok(e) => e.path(),
            Err(e) => {
                eprintln!("relay: nonce prune: unreadable entry kept: {e}");
                continue;
            }
        };
        match fs::read_to_string(&p).map(|s| s.trim().parse::<i64>()) {
            Ok(Ok(ts)) if now - ts > 2 * WINDOW_SECS => {
                if let Err(e) = fs::remove_file(&p) {
                    eprintln!("relay: nonce prune: cannot remove {}: {e}", p.display());
                }
            }
            Ok(Ok(_)) => {}
            _ => eprintln!(
                "relay: nonce prune: unparseable nonce kept: {}",
                p.display()
            ),
        }
    }
}

// ------------------------------------------------------------------ HTTP

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    /// Exactly one value, or an error when absent / duplicated.
    fn header(&self, name: &str) -> Result<&str, Resp> {
        let mut found = self
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str());
        match (found.next(), found.next()) {
            (Some(v), None) => Ok(v),
            (None, _) => Err(err(401, &format!("missing header {name}"))),
            _ => Err(err(400, &format!("duplicate header {name}"))),
        }
    }
}

fn handle_conn(mut stream: TcpStream, cfg: &Config, lock: &Mutex<()>) {
    if stream.set_read_timeout(Some(IO_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(IO_TIMEOUT)).is_err()
    {
        return;
    }
    let r = match read_request(&mut stream) {
        Ok(req) => handle(cfg, lock, &req),
        Err(r) => r,
    };
    let _ = write_resp(&mut stream, &r);
}

fn write_resp(stream: &mut TcpStream, r: &Resp) -> std::io::Result<()> {
    let reason = match r.status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        r.status,
        r.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(r.body.as_bytes())?;
    stream.flush()
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn read_request(stream: &mut TcpStream) -> Result<Request, Resp> {
    let start = Instant::now();
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = find_header_end(&buf) {
            break i;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(err(413, "headers too large"));
        }
        if start.elapsed() > REQUEST_DEADLINE {
            return Err(err(400, "request timeout"));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(err(400, "truncated request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return Err(err(400, "read error")),
        }
    };
    if head_end > MAX_HEADER_BYTES {
        return Err(err(413, "headers too large"));
    }
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| err(400, "non-utf8 headers"))?;
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or("");
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(err(400, "bad request line"));
    };
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(err(400, "bad http version"));
    }
    let mut headers = Vec::new();
    for l in lines {
        // obs-fold (a continuation line) is ambiguous between parsers.
        if l.starts_with(' ') || l.starts_with('\t') {
            return Err(err(400, "obs-fold header"));
        }
        let Some((k, v)) = l.split_once(':') else {
            return Err(err(400, "bad header line"));
        };
        headers.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    let mut content_length: Option<usize> = None;
    for (k, v) in &headers {
        if k.eq_ignore_ascii_case("transfer-encoding") {
            return Err(err(501, "transfer-encoding unsupported"));
        }
        if k.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(err(400, "duplicate content-length"));
            }
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err(400, "bad content-length"));
            }
            content_length = Some(v.parse().map_err(|_| err(400, "bad content-length"))?);
        }
    }
    let has_body_method = method == "PUT" || method == "POST";
    let len = match content_length {
        Some(n) => n,
        None if has_body_method => return Err(err(411, "content-length required")),
        None => 0,
    };
    if len > MAX_BODY_BYTES {
        return Err(err(413, "body too large"));
    }
    let mut body: Vec<u8> = buf[head_end + 4..].to_vec();
    if body.len() > len {
        return Err(err(400, "body longer than content-length"));
    }
    while body.len() < len {
        if start.elapsed() > REQUEST_DEADLINE {
            return Err(err(400, "request timeout"));
        }
        let want = (len - body.len()).min(chunk.len());
        match stream.read(&mut chunk[..want]) {
            Ok(0) => return Err(err(400, "truncated body")),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => return Err(err(400, "read error")),
        }
    }
    Ok(Request {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        body,
    })
}

// ------------------------------------------------------------------ auth

enum Role {
    Machine(String),
    Human,
}

/// Ids become path components and `ssh-keygen -I` values: a conservative
/// whitelist, no separators, no leading dot (so no `.` / `..`), no NUL.
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || s.len() % 2 != 0 {
        return None;
    }
    let nib = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    s.as_bytes()
        .chunks(2)
        .map(|p| Some(nib(p[0])? << 4 | nib(*p.get(1)?)?))
        .collect()
}

fn hex_encode(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn uniq() -> String {
    static C: AtomicU64 = AtomicU64::new(0);
    let n = C.fetch_add(1, Ordering::SeqCst);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{t}-{n}", std::process::id())
}

/// `ssh-keygen -Y verify`; true only on a clean exit 0. Spawn failure,
/// signal death, any non-zero status: not verified.
fn ssh_verify(cfg: &Config, principal: &str, ns: &str, sig: &[u8], msg: &[u8]) -> Result<bool, ()> {
    let sigfile = cfg.data.join("tmp").join(format!("sig-{}", uniq()));
    fs::write(&sigfile, sig).map_err(|_| ())?;
    let res = (|| {
        // Pinned absolute path with owner/mode/symlink/parent-chain check
        // (harness_core::remote_sig); PATH is never consulted. No trustworthy
        // candidate: Err, i.e. not verified, nothing stored.
        let keygen = harness_core::remote_sig::ssh_keygen_path().map_err(|_| ())?;
        let mut child = Command::new(keygen)
            .args(["-Y", "verify", "-f"])
            .arg(&cfg.allowed)
            .args(["-I", principal, "-n", ns, "-s"])
            .arg(&sigfile)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| ())?;
        if let Some(mut si) = child.stdin.take() {
            // A write failure (child exited early) is judged by the status.
            let _ = si.write_all(msg);
        }
        // A verifier that outlives VERIFY_TIMEOUT is killed and the request
        // is not verified (a 500, nothing stored).
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) => return Ok(st.success()),
                Ok(None) if started.elapsed() < VERIFY_TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(());
                }
            }
        }
    })();
    let _ = fs::remove_file(&sigfile);
    res
}

/// Signature verification only (no shared state touched, so it runs OUTSIDE
/// the global lock). Returns the role, the nonce record path and the timestamp.
fn authenticate(cfg: &Config, req: &Request) -> Result<(Role, PathBuf, i64), Resp> {
    let key_id = req.header("X-Harness-Key-Id")?;
    let ts_s = req.header("X-Harness-Timestamp")?;
    let nonce = req.header("X-Harness-Nonce")?;
    let sig_hex = req.header("X-Harness-Signature")?;
    if !valid_id(key_id) {
        return Err(err(401, "bad key id"));
    }
    if nonce.is_empty() || nonce.len() > 128 || !nonce.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(err(401, "bad nonce"));
    }
    let ts: i64 = ts_s.parse().map_err(|_| err(401, "bad timestamp"))?;
    let now = now_secs().ok_or_else(|| err(500, "clock unavailable"))?;
    if (now - ts).abs() > WINDOW_SECS {
        return Err(err(401, "timestamp outside window"));
    }
    let sig = hex_decode(sig_hex).ok_or_else(|| err(401, "bad signature encoding"))?;
    let msg = format!(
        "{}\n{}\n{}\n{ts}\n{nonce}\n",
        req.method,
        req.target,
        hex_encode(&Sha256::digest(&req.body))
    );
    let role = if ssh_verify(cfg, key_id, MACHINE_NS, &sig, msg.as_bytes())
        .map_err(|_| err(500, "verifier unavailable"))?
    {
        Role::Machine(key_id.to_owned())
    } else if ssh_verify(cfg, key_id, HUMAN_NS, &sig, msg.as_bytes())
        .map_err(|_| err(500, "verifier unavailable"))?
    {
        Role::Human
    } else {
        return Err(err(401, "signature does not verify"));
    };
    let name = hex_encode(&Sha256::digest(format!("{key_id}\0{nonce}").as_bytes()));
    Ok((role, cfg.data.join("nonces").join(name), ts))
}

/// Only a verified request may burn a nonce (the caller reaches this only
/// after `authenticate` succeeded). create_new is the atomic check-and-record;
/// the caller holds the global lock and the write it guards happens after
/// this returns.
fn record_nonce(path: &Path, ts: i64) -> Result<(), Resp> {
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut f) => {
            if f.write_all(ts.to_string().as_bytes()).is_err() || f.sync_all().is_err() {
                return Err(err(500, "nonce store failed"));
            }
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(err(401, "nonce reused")),
        Err(_) => return Err(err(500, "nonce store failed")),
    }
    Ok(())
}

// ------------------------------------------------------------------ storage

fn write_file(cfg: &Config, dest: &Path, bytes: &[u8], replace: bool) -> Result<(), Resp> {
    let fail = |_| err(500, "storage failure");
    let parent = dest.parent().ok_or_else(|| err(500, "storage failure"))?;
    fs::create_dir_all(parent).map_err(fail)?;
    let tmp = cfg.data.join("tmp").join(format!("w-{}", uniq()));
    let res = (|| -> Result<(), Resp> {
        let mut f = fs::File::create(&tmp).map_err(fail)?;
        f.write_all(bytes).map_err(fail)?;
        f.sync_all().map_err(fail)?;
        if replace {
            fs::rename(&tmp, dest).map_err(fail)
        } else {
            match fs::hard_link(&tmp, dest) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(err(409, "already exists")),
                Err(e) => Err(fail(e)),
            }
        }
    })();
    let _ = fs::remove_file(&tmp);
    res
}

fn read_json_dir(dir: &Path) -> Result<Vec<(String, Value)>, Resp> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err(err(500, "storage read failure")),
    };
    let mut out = Vec::new();
    for e in rd {
        let e = e.map_err(|_| err(500, "storage read failure"))?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") {
            continue;
        }
        let bytes = fs::read(e.path()).map_err(|_| err(500, "storage read failure"))?;
        let v: Value =
            serde_json::from_slice(&bytes).map_err(|_| err(500, "stored file corrupt"))?;
        out.push((name, v));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

// ------------------------------------------------------------------ routes

/// Verify first (slow, unlocked), then take the lock only for the nonce
/// check+record and the storage write. A nonce is recorded only after the
/// signature verified.
fn handle(cfg: &Config, lock: &Mutex<()>, req: &Request) -> Resp {
    let (role, nonce_path, ts) = match authenticate(cfg, req) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(r) = record_nonce(&nonce_path, ts) {
        return r;
    }
    match route(cfg, req, role) {
        Ok(r) | Err(r) => r,
    }
}

fn route(cfg: &Config, req: &Request, role: Role) -> Result<Resp, Resp> {
    let target = req.target.as_str();
    if target.contains('?') || target.contains('#') {
        return Err(err(400, "query not supported"));
    }
    let segs: Vec<&str> = target.split('/').collect();
    match (req.method.as_str(), segs.as_slice()) {
        ("PUT", ["", "v1", "outbox", machine, file]) => {
            let (machine, ask) = (check_id(machine)?, check_ask_file(file)?);
            own(&role, machine)?;
            let v: Value =
                serde_json::from_slice(&req.body).map_err(|_| err(400, "body is not JSON"))?;
            if !v.is_object() {
                return Err(err(400, "body must be a JSON object"));
            }
            let dest = cfg
                .data
                .join("outbox-published")
                .join(machine)
                .join(format!("{ask}.json"));
            write_file(cfg, &dest, &req.body, true)?;
            Ok(resp(200, json!({"stored": true}).to_string()))
        }
        ("DELETE", ["", "v1", kind @ ("outbox" | "answers"), machine, file]) => {
            // Ack (R9): the owning machine removes an ask / its answer once
            // applied or superseded. Runs under the global storage lock held
            // by `handle`; ids validated as for PUT.
            let (machine, ask) = (check_id(machine)?, check_ask_file(file)?);
            own(&role, machine)?;
            let dir = if *kind == "outbox" {
                "outbox-published"
            } else {
                "answers"
            };
            let dest = cfg.data.join(dir).join(machine).join(format!("{ask}.json"));
            match std::fs::remove_file(&dest) {
                Ok(()) => Ok(resp(200, json!({"deleted": true}).to_string())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(err(404, "no such file")),
                Err(_) => Err(err(500, "storage delete failure")),
            }
        }
        ("PUT", ["", "v1", "status", machine]) => {
            let machine = check_id(machine)?;
            own(&role, machine)?;
            let v: Value =
                serde_json::from_slice(&req.body).map_err(|_| err(400, "body is not JSON"))?;
            if v.get("machine").and_then(Value::as_str) != Some(machine) {
                return Err(err(400, "body machine must equal the path machine"));
            }
            let received_ms = now_millis().ok_or_else(|| err(500, "clock failure"))?;
            // The relay stamps receipt time itself; the machine's own
            // `synced_at` is display-only and never decides freshness.
            let rec = json!({"received_ms": received_ms, "snapshot": v});
            let bytes = serde_json::to_vec(&rec).map_err(|_| err(500, "storage failure"))?;
            let dest = cfg.data.join("status").join(format!("{machine}.json"));
            write_file(cfg, &dest, &bytes, true)?;
            Ok(resp(200, json!({"stored": true}).to_string()))
        }
        ("GET", ["", "v1", "answers", machine]) => {
            let machine = check_id(machine)?;
            own(&role, machine)?;
            let files = read_json_dir(&cfg.data.join("answers").join(machine))?;
            let map: Map<String, Value> = files.into_iter().collect();
            Ok(resp(200, json!({ "files": map }).to_string()))
        }
        ("POST", ["", "mcp"]) => {
            if !matches!(role, Role::Human) {
                return Err(err(403, "machine keys cannot use MCP tools"));
            }
            mcp(cfg, &req.body)
        }
        (
            _,
            ["", "v1", "outbox", ..]
            | ["", "v1", "answers", ..]
            | ["", "v1", "status", ..]
            | ["", "mcp"],
        ) => Err(err(405, "method not allowed")),
        _ => Err(err(404, "not found")),
    }
}

fn check_id(s: &str) -> Result<&str, Resp> {
    if valid_id(s) {
        Ok(s)
    } else {
        Err(err(400, "invalid id"))
    }
}

fn check_ask_file(file: &str) -> Result<&str, Resp> {
    let id = file
        .strip_suffix(".json")
        .ok_or_else(|| err(400, "ask file must end in .json"))?;
    check_id(id)
}

fn own(role: &Role, machine: &str) -> Result<(), Resp> {
    match role {
        Role::Machine(p) if p == machine => Ok(()),
        _ => Err(err(403, "not your machine")),
    }
}

// ------------------------------------------------------------------ MCP

fn rpc_ok(id: &Value, result: Value) -> Resp {
    resp(
        200,
        json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
    )
}

fn rpc_err(http: u16, id: &Value, code: i64, msg: &str) -> Resp {
    resp(
        http,
        json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}}).to_string(),
    )
}

fn tool_text(id: &Value, v: &Value) -> Resp {
    rpc_ok(
        id,
        json!({"content":[{"type":"text","text":v.to_string()}]}),
    )
}

fn mcp(cfg: &Config, body: &[u8]) -> Result<Resp, Resp> {
    let v: Value = serde_json::from_slice(body)
        .map_err(|_| rpc_err(400, &Value::Null, -32700, "parse error"))?;
    let id = v.get("id").cloned().unwrap_or(Value::Null);
    if v.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(rpc_err(400, &id, -32600, "not JSON-RPC 2.0"));
    }
    let method = v
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| rpc_err(400, &id, -32600, "missing method"))?;
    match method {
        "initialize" => Ok(rpc_ok(
            &id,
            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},
                   "serverInfo":{"name":"relay","version":env!("CARGO_PKG_VERSION")}}),
        )),
        "notifications/initialized" => Ok(resp(202, "")),
        "tools/list" => Ok(rpc_ok(&id, json!({"tools": tool_defs()}))),
        "tools/call" => {
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match name {
                "list_asks" => list_asks(cfg, &id),
                "get_status" => get_status(cfg, &id),
                "submit_answer" => submit_answer(cfg, &id, &args),
                _ => Err(rpc_err(400, &id, -32602, "unknown tool")),
            }
        }
        _ => Ok(rpc_err(200, &id, -32601, "method not found")),
    }
}

fn tool_defs() -> Value {
    json!([
        {"name":"list_asks","description":"List all asks published by machines.",
         "inputSchema":{"type":"object","properties":{}}},
        {"name":"get_status",
         "description":"Read-only status mirror of every enrolled machine; stale or never-synced machines are state unknown with no snapshot.",
         "inputSchema":{"type":"object","properties":{}}},
        {"name":"submit_answer",
         "description":"Store a signed answer file for a published ask. The relay does not verify it; the machine does.",
         "inputSchema":{"type":"object",
            "properties":{"machine":{"type":"string"},"ask_id":{"type":"string"},
                          "answer_file":{"type":"object"}},
            "required":["machine","ask_id","answer_file"]}}
    ])
}

/// Principals enrolled in the machine namespace. An unreadable or invalid
/// allowed_signers is an error (never an empty list = "no machines").
fn enrolled_machines(cfg: &Config) -> Result<Vec<String>, Resp> {
    let text =
        fs::read_to_string(&cfg.allowed).map_err(|_| err(500, "allowed-signers unreadable"))?;
    let mut out = Vec::new();
    for l in text.lines() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let (p, ns) = parse_allowed_line(t).map_err(|_| err(500, "allowed-signers invalid"))?;
        if ns == MACHINE_NS && !out.contains(&p) {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

/// One mirror entry. Anything not positively fresh is `unknown` with a null
/// snapshot (never zeros / empty lists); an unreadable or malformed stored
/// record is also `unknown`, with synced_at null.
fn status_entry(cfg: &Config, machine: &str, now_ms: i64) -> Value {
    let unknown = |synced_at: Value, age: Value| {
        json!({"machine": machine, "state": "unknown", "synced_at": synced_at,
               "age_secs": age, "stale": true, "snapshot": null})
    };
    let path = cfg.data.join("status").join(format!("{machine}.json"));
    let rec: Value = match fs::read(&path) {
        Ok(b) => match serde_json::from_slice(&b) {
            Ok(v) => v,
            Err(_) => return unknown(Value::Null, Value::Null),
        },
        Err(_) => return unknown(Value::Null, Value::Null),
    };
    let (Some(rx), Some(snap)) = (
        rec.get("received_ms").and_then(Value::as_i64),
        rec.get("snapshot").filter(|s| s.is_object()),
    ) else {
        return unknown(Value::Null, Value::Null);
    };
    let synced_at = snap.get("synced_at").cloned().unwrap_or(Value::Null);
    let age_ms = now_ms.saturating_sub(rx).max(0);
    let age = json!(age_ms / 1000);
    let limit_ms = i64::try_from(cfg.status_stale_secs)
        .unwrap_or(i64::MAX / 1000)
        .saturating_mul(1000);
    if age_ms > limit_ms {
        return unknown(synced_at, age);
    }
    json!({"machine": machine, "state": "ok", "synced_at": synced_at,
           "age_secs": age, "stale": false, "snapshot": snap})
}

fn get_status(cfg: &Config, id: &Value) -> Result<Resp, Resp> {
    let now_ms = now_millis().ok_or_else(|| err(500, "clock failure"))?;
    let machines: Vec<Value> = enrolled_machines(cfg)?
        .iter()
        .map(|m| status_entry(cfg, m, now_ms))
        .collect();
    Ok(tool_text(id, &json!({ "machines": machines })))
}

fn list_asks(cfg: &Config, id: &Value) -> Result<Resp, Resp> {
    let root = cfg.data.join("outbox-published");
    let mut asks = Vec::new();
    let rd = fs::read_dir(&root).map_err(|_| err(500, "storage read failure"))?;
    let mut machines = Vec::new();
    for e in rd {
        let e = e.map_err(|_| err(500, "storage read failure"))?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !valid_id(&name) || !e.path().is_dir() {
            return Err(err(500, "unexpected entry in outbox-published"));
        }
        machines.push(name);
    }
    machines.sort();
    for m in machines {
        for (file, v) in read_json_dir(&root.join(&m))? {
            let Value::Object(mut o) = v else {
                return Err(err(500, "stored ask is not an object"));
            };
            let ask_id = file.trim_end_matches(".json").to_owned();
            o.insert("machine".into(), Value::String(m.clone()));
            o.insert("ask_id".into(), Value::String(ask_id));
            asks.push(Value::Object(o));
        }
    }
    Ok(tool_text(id, &json!({ "asks": asks })))
}

fn submit_answer(cfg: &Config, id: &Value, args: &Value) -> Result<Resp, Resp> {
    let bad = |m: &str| rpc_err(400, id, -32602, m);
    let machine = args
        .get("machine")
        .and_then(Value::as_str)
        .filter(|s| valid_id(s))
        .ok_or_else(|| bad("invalid machine"))?;
    let ask = args
        .get("ask_id")
        .and_then(Value::as_str)
        .filter(|s| valid_id(s))
        .ok_or_else(|| bad("invalid ask_id"))?;
    let answer = match args.get("answer_file") {
        Some(v) if !v.is_null() => v,
        _ => return Err(bad("answer_file required")),
    };
    let published = cfg
        .data
        .join("outbox-published")
        .join(machine)
        .join(format!("{ask}.json"));
    match published.try_exists() {
        Ok(true) => {}
        Ok(false) => return Err(rpc_err(404, id, -32602, "no such published ask")),
        Err(_) => return Err(err(500, "storage read failure")),
    }
    let bytes = serde_json::to_vec(answer).map_err(|_| bad("answer_file not serializable"))?;
    let dest = cfg
        .data
        .join("answers")
        .join(machine)
        .join(format!("{ask}.json"));
    // Latest signed answer wins (D8 re-signing, correcting an unapplied
    // answer). Atomic tmp+rename; safety stays on the machine (R1-R3).
    write_file(cfg, &dest, &bytes, true)?;
    Ok(tool_text(
        id,
        &json!({"stored": format!("{machine}/{ask}.json")}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_reject_traversal() {
        for bad in ["", ".", "..", "a/b", "a\\b", "a\0b", "%2e%2e", ".x", "a b"] {
            assert!(!valid_id(bad), "{bad:?}");
        }
        assert!(valid_id("machine-a_1.x"));
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(hex_decode(&hex_encode(b"abc")), Some(b"abc".to_vec()));
        assert_eq!(hex_decode("zz"), None);
        assert_eq!(hex_decode("abc"), None);
    }
}
