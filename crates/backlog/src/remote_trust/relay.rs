//! HTTP(S) transport for `backlog remote sync --relay URL` (docs/specs/
//! remote-coordination.md §4.2, §4.5, R6). `https://` is spoken by the system
//! `curl` (argv vector, never a shell; `--proto =https`, no redirects, CA
//! verification always on, `--relay-ca FILE` -> `--cacert`). Plain `http://` to
//! a non-loopback host is refused unless `--allow-insecure-http` is given.
//! Every other scheme is refused rather than silently downgraded.
//!
//! Every request is signed with the machine key
//! (`$HOME/.harness/remote/machine-key`) over
//! `METHOD\npath\nsha256hex(body)\nts\nnonce\n` using
//! `ssh-keygen -Y sign -n harness-machine-v1@yukineko`. The exit status of
//! ssh-keygen is checked; a request that could not be signed is never sent
//! unsigned. A non-2xx status, a short body or a malformed response is a
//! failure, never "no answers".

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

use super::MACHINE_NS;

const TIMEOUT: Duration = Duration::from_secs(10);
/// Overall deadline for one request/response exchange (review 0078 F5): the
/// per-read timeout alone lets a slow-drip peer hold the sync forever.
const DEADLINE: Duration = Duration::from_secs(30);
const MAX_RESPONSE: usize = 16 * 1024 * 1024;
const STATUS_MARK: &str = "\n--harness-http-status:";

/// How `backlog remote sync --relay` should reach the relay.
#[derive(Clone, Debug)]
pub(crate) struct RelayCfg {
    pub(crate) url: String,
    /// `--relay-ca FILE`: extra CA bundle for https (curl `--cacert`).
    pub(crate) ca: Option<PathBuf>,
    /// `--allow-insecure-http`: permit plain http to a non-loopback host.
    pub(crate) allow_insecure_http: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Http,
    Https,
}

pub(crate) struct Relay {
    scheme: Scheme,
    /// Set when the transport is refused; every request fails with it.
    refusal: Option<String>,
    host: String,
    port: u16,
    ca: Option<PathBuf>,
    /// The request principal (`X-Harness-Key-Id`): a machine id, or the human
    /// principal of `backlog remote asks|answer`.
    machine: String,
    key: PathBuf,
    /// SSH namespace the request signature is made under.
    ns: &'static str,
    scratch: PathBuf,
}

impl Relay {
    /// Validate the URL and the machine key BEFORE anything is sent.
    pub(crate) fn new(cfg: &RelayCfg, machine: &str, remote: &Path) -> Result<Relay> {
        Relay::with_key(
            cfg,
            machine,
            &remote.join("machine-key"),
            MACHINE_NS,
            "machine-key",
            remote,
        )
    }

    /// Same transport, signing requests as `principal` with `key` under
    /// namespace `ns`. `key_label` names the key in the refusal message.
    pub(crate) fn with_key(
        cfg: &RelayCfg,
        principal: &str,
        key: &Path,
        ns: &'static str,
        key_label: &str,
        remote: &Path,
    ) -> Result<Relay> {
        let machine = principal;
        let (scheme, host, port) = parse_url(&cfg.url)?;
        let mut refusal = None;
        if scheme == Scheme::Http {
            let local = host == "localhost" || host == "127.0.0.1" || host == "[::1]";
            if !local {
                if !cfg.allow_insecure_http {
                    // Deferred to the first request, not raised here: the sync
                    // stages the outbox BEFORE touching the transport, and a
                    // refused transport must still leave the ask retained.
                    refusal = Some(format!(
                        "relay {host} is not loopback and plain http:// is unencrypted: refused \
                         before connecting, nothing sent (use https://, or pass \
                         --allow-insecure-http if a TLS-terminating path you configured \
                         protects it)"
                    ));
                } else {
                    eprintln!(
                        "warning: relay {host} is reached over plain http (--allow-insecure-http)"
                    );
                }
            }
        }
        let key = key.to_path_buf();
        if !key.is_file() {
            bail!(
                "{key_label} {} is missing: requests to the relay cannot be signed, nothing sent",
                key.display()
            );
        }
        let scratch = remote.join("relay-tmp");
        make_private_dir(&scratch)?;
        Ok(Relay {
            scheme,
            refusal,
            host,
            port,
            ca: cfg.ca.clone(),
            machine: machine.to_owned(),
            key,
            ns,
            scratch,
        })
    }

    /// One MCP `tools/call` (human principals only; the relay refuses machine
    /// keys). Returns the tool's JSON text payload; a JSON-RPC error, a
    /// non-2xx status or a malformed reply is an Err.
    pub(crate) fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let body = serde_json::to_vec(&serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }))?;
        let raw = self.request("POST", "/mcp", &body)?;
        let v: serde_json::Value = serde_json::from_slice(&raw)
            .map_err(|e| anyhow!("relay MCP reply is not JSON: {e}"))?;
        if let Some(e) = v.get("error") {
            bail!("relay MCP error: {e}");
        }
        if v["result"]["isError"].as_bool() == Some(true) {
            bail!("relay MCP tool {name} failed: {}", v["result"]);
        }
        let text = v["result"]["content"][0]["text"]
            .as_str()
            .ok_or_else(|| anyhow!("relay MCP reply for {name} has no text content"))?;
        serde_json::from_str(text).map_err(|e| anyhow!("relay {name} result is not JSON: {e}"))
    }

    /// PUT one outbox record. `name` is `<ask-id>.json`.
    pub(crate) fn publish(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let path = format!("/v1/outbox/{}/{}", self.machine, name);
        self.request("PUT", &path, bytes).map(|_| ())
    }

    /// DELETE one of this machine's relay files (R9 ack). `kind` is `outbox`
    /// or `answers`; `name` is `<ask-id>.json`. A 404 means it is already
    /// gone, which is the state we want, so it is success; every other
    /// failure is an `Err` (the caller retries on the next sync).
    pub(crate) fn delete(&self, kind: &str, name: &str) -> Result<()> {
        let path = format!("/v1/{kind}/{}/{}", self.machine, name);
        match self.request("DELETE", &path, b"") {
            Ok(_) => Ok(()),
            Err(e) if format!("{e:#}").contains("relay answered HTTP 404") => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// PUT this machine's status snapshot (R7, display-only mirror).
    pub(crate) fn put_status(&self, bytes: &[u8]) -> Result<()> {
        let path = format!("/v1/status/{}", self.machine);
        self.request("PUT", &path, bytes).map(|_| ())
    }

    /// GET this machine's answers into a fresh private staging dir under
    /// `remote` and return it, so the R4 verify/apply loop runs on real files.
    pub(crate) fn fetch_to_dir(&self, remote: &Path) -> Result<PathBuf> {
        let path = format!("/v1/answers/{}", self.machine);
        let body = self.request("GET", &path, b"")?;
        let v: serde_json::Value =
            serde_json::from_slice(&body).context("relay answers response is not JSON")?;
        let files = v
            .get("files")
            .and_then(|f| f.as_object())
            .ok_or_else(|| anyhow!("relay answers response has no `files` object"))?;
        let dir = remote.join("relay-answers");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).with_context(|| format!("clear {}", dir.display()))?;
        }
        make_private_dir(&dir)?;
        for (name, content) in files {
            let ok = name.ends_with(".json")
                && name.len() > 5
                && !name.contains(['/', '\\', '\0'])
                && !name.starts_with('.');
            if !ok {
                bail!("relay returned an unsafe answer file name {name:?}");
            }
            let bytes = serde_json::to_vec(content)?;
            std::fs::write(dir.join(name), bytes)
                .with_context(|| format!("stage answer {name}"))?;
        }
        Ok(dir)
    }

    fn request(&self, method: &str, path: &str, body: &[u8]) -> Result<Vec<u8>> {
        if let Some(r) = &self.refusal {
            bail!("{r}");
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock is before 1970")?
            .as_secs();
        let nonce = random_hex(16)?;
        let msg = format!("{method}\n{path}\n{}\n{ts}\n{nonce}\n", sha_hex(body));
        let sig = self.sign(msg.as_bytes())?;
        let headers = [
            ("Content-Type", "application/json".to_owned()),
            ("X-Harness-Key-Id", self.machine.clone()),
            ("X-Harness-Timestamp", ts.to_string()),
            ("X-Harness-Nonce", nonce),
            ("X-Harness-Signature", hex(sig.as_bytes())),
        ];
        if self.scheme == Scheme::Https {
            return self.request_curl(method, path, body, &headers);
        }
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\
             Content-Length: {}\r\n",
            self.host,
            self.port,
            body.len(),
        );
        for (k, v) in &headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        let addr = (self.host.trim_matches(['[', ']']), self.port)
            .to_socket_addrs()
            .with_context(|| format!("unreachable: cannot resolve relay {}", self.host))?
            .next()
            .ok_or_else(|| anyhow!("unreachable: relay {} has no address", self.host))?;
        let mut s = TcpStream::connect_timeout(&addr, TIMEOUT)
            .with_context(|| format!("unreachable: relay {addr} refused or timed out"))?;
        s.set_read_timeout(Some(TIMEOUT))?;
        s.set_write_timeout(Some(TIMEOUT))?;
        s.write_all(head.as_bytes())
            .and_then(|()| s.write_all(body))
            .context("unreachable: write to relay failed")?;
        let deadline = Instant::now() + DEADLINE;
        let mut raw = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("unreachable: relay response not complete within {DEADLINE:?}");
            }
            s.set_read_timeout(Some(left.min(TIMEOUT)))?;
            let n = s
                .read(&mut chunk)
                .context("unreachable: reading the relay response failed")?;
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
            if raw.len() > MAX_RESPONSE {
                bail!("relay response exceeds {MAX_RESPONSE} bytes");
            }
        }
        parse_response(&raw)
    }

    /// https:// via the system `curl`, argv only (no shell). Same response
    /// rules as the http path: non-2xx, missing status or oversize is failure.
    fn request_curl(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        headers: &[(&str, String)],
    ) -> Result<Vec<u8>> {
        use std::process::{Command, Stdio};
        let url = format!("https://{}:{}{}", self.host, self.port, path);
        let mut args: Vec<std::ffi::OsString> = Vec::new();
        let mut push = |a: &str| args.push(a.into());
        // `push` borrows `args` only until the --write-out argument below.
        push("-q");
        push("--proto");
        push("=https");
        push("--silent");
        push("--show-error");
        push("--max-time");
        push(&DEADLINE.as_secs().to_string());
        push("--connect-timeout");
        push(&TIMEOUT.as_secs().to_string());
        push("--max-filesize");
        push(&MAX_RESPONSE.to_string());
        push("-X");
        push(method);
        for (k, v) in headers {
            if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
                bail!("refusing to send header {k:?}: contains a control character");
            }
            push("-H");
            push(&format!("{k}: {v}"));
        }
        push("--write-out");
        push(&format!("{STATUS_MARK}%{{http_code}}"));
        if let Some(ca) = &self.ca {
            args.push("--cacert".into());
            args.push(ca.as_os_str().to_owned());
        }
        let bodyfile = if body.is_empty() {
            None
        } else {
            let f = self
                .scratch
                .join(format!("body-{}-{}", std::process::id(), random_hex(8)?));
            std::fs::write(&f, body).context("stage request body for curl")?;
            args.push("--data-binary".into());
            let mut at = std::ffi::OsString::from("@");
            at.push(f.as_os_str());
            args.push(at);
            Some(f)
        };
        args.push("--".into());
        args.push(url.into());
        let res = (|| -> Result<Vec<u8>> {
            let mut child = Command::new("curl")
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| {
                    anyhow!("cannot run curl (needed for https:// relays; is it on PATH?): {e}; nothing sent")
                })?;
            let mut stderr = child.stderr.take().context("curl stderr")?;
            let errt = std::thread::spawn(move || {
                let mut s = String::new();
                let _ = std::io::Read::take(&mut stderr, 64 * 1024).read_to_string(&mut s);
                s
            });
            let mut out = Vec::new();
            let mut stdout = child.stdout.take().context("curl stdout")?;
            let read =
                std::io::Read::take(&mut stdout, MAX_RESPONSE as u64 + 256).read_to_end(&mut out);
            if out.len() > MAX_RESPONSE {
                let _ = child.kill();
            }
            let status = child.wait().context("wait for curl")?;
            let err = errt.join().unwrap_or_default();
            if out.len() > MAX_RESPONSE {
                bail!("relay response exceeds {MAX_RESPONSE} bytes");
            }
            read.context("read curl output")?;
            if !status.success() {
                bail!("curl failed ({status}): {}", err.trim());
            }
            let text_at = out
                .windows(STATUS_MARK.len())
                .rposition(|w| w == STATUS_MARK.as_bytes())
                .ok_or_else(|| anyhow!("curl gave no HTTP status; treating as failure"))?;
            let code: u16 = std::str::from_utf8(&out[text_at + STATUS_MARK.len()..])
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| anyhow!("curl HTTP status is malformed"))?;
            out.truncate(text_at);
            if !(200..300).contains(&code) {
                bail!(
                    "relay answered HTTP {code}: {}",
                    String::from_utf8_lossy(&out[..out.len().min(300)])
                );
            }
            Ok(out)
        })();
        if let Some(f) = bodyfile {
            let _ = std::fs::remove_file(f);
        }
        res
    }

    pub(crate) fn sign(&self, msg: &[u8]) -> Result<String> {
        let file = self
            .scratch
            .join(format!("msg-{}-{}", std::process::id(), random_hex(8)?));
        let sigfile = PathBuf::from(format!("{}.sig", file.display()));
        let res = (|| -> Result<String> {
            std::fs::write(&file, msg).context("write message to sign")?;
            let out = super::run_ssh_keygen(
                &[
                    "-Y".as_ref(),
                    "sign".as_ref(),
                    "-q".as_ref(),
                    "-n".as_ref(),
                    self.ns.as_ref(),
                    "-f".as_ref(),
                    self.key.as_os_str(),
                    file.as_os_str(),
                ],
                None,
            )?;
            if !out.status.success() {
                bail!(
                    "ssh-keygen could not sign the request ({}): {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            std::fs::read_to_string(&sigfile).context("read signature")
        })();
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(&sigfile);
        res
    }
}

fn parse_url(url: &str) -> Result<(Scheme, String, u16)> {
    let (scheme, rest, default_port) = if let Some(r) = url.strip_prefix("http://") {
        (Scheme::Http, r, 80)
    } else if let Some(r) = url.strip_prefix("https://") {
        (Scheme::Https, r, 443)
    } else {
        bail!("relay URL {url:?} refused: only http:// and https:// are spoken");
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ']) {
        bail!("relay URL {url:?} must be scheme://host[:port] with no path, query or userinfo");
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (
            h,
            p.parse::<u16>()
                .map_err(|_| anyhow!("relay URL {url:?} has a bad port"))?,
        ),
        _ => (rest, default_port),
    };
    if host.is_empty() {
        bail!("relay URL {url:?} has no host");
    }
    Ok((scheme, host.to_owned(), port))
}

fn parse_response(raw: &[u8]) -> Result<Vec<u8>> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow!("relay response is truncated or malformed (no header end)"))?;
    let head = std::str::from_utf8(&raw[..split]).context("relay response head is not UTF-8")?;
    let body = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.split_whitespace();
    let proto = parts.next().unwrap_or_default();
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .filter(|_| proto.starts_with("HTTP/1."))
        .ok_or_else(|| anyhow!("relay status line is malformed: {status_line:?}"))?;
    let mut len: Option<usize> = None;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("transfer-encoding") {
                bail!("relay used transfer-encoding, which is not supported");
            }
            if k.eq_ignore_ascii_case("content-length") {
                len = Some(
                    v.trim()
                        .parse()
                        .map_err(|_| anyhow!("relay content-length is malformed"))?,
                );
            }
        }
    }
    if !(200..300).contains(&status) {
        bail!(
            "relay answered HTTP {status}: {}",
            String::from_utf8_lossy(&body[..body.len().min(300)])
        );
    }
    let len = len.ok_or_else(|| anyhow!("relay response has no content-length"))?;
    if body.len() != len {
        bail!(
            "relay response body is {} bytes, content-length said {len} (truncated?)",
            body.len()
        );
    }
    Ok(body.to_vec())
}

fn make_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("create {}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("chmod {}", dir.display()))
}

pub(crate) fn random_hex(n: usize) -> Result<String> {
    let mut buf = vec![0u8; n];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .context("cannot read /dev/urandom for the request nonce")?;
    Ok(hex(&buf))
}

fn sha_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
