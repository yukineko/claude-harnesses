//! HTTP transport for `backlog remote sync --relay URL` (docs/specs/
//! remote-coordination.md §4.2, §4.5, R6). Plain `http://` only: TLS is the
//! reverse proxy's job (D-R6-c); `https://` and every other scheme are refused
//! rather than silently downgraded.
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
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

use super::MACHINE_NS;

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: usize = 16 * 1024 * 1024;

pub(crate) struct Relay {
    host: String,
    port: u16,
    machine: String,
    key: PathBuf,
    scratch: PathBuf,
}

impl Relay {
    /// Validate the URL and the machine key BEFORE anything is sent.
    pub(crate) fn new(url: &str, machine: &str, remote: &Path) -> Result<Relay> {
        let (host, port) = parse_url(url)?;
        let local = host == "localhost" || host == "127.0.0.1" || host == "[::1]";
        if !local {
            eprintln!(
                "warning: relay {host} is not localhost and is reached over plain http; \
                 only use this behind a TLS-terminating path you configured"
            );
        }
        let key = remote.join("machine-key");
        if !key.is_file() {
            bail!(
                "machine-key {} is missing: requests to the relay cannot be signed, nothing sent",
                key.display()
            );
        }
        let scratch = remote.join("relay-tmp");
        make_private_dir(&scratch)?;
        Ok(Relay {
            host,
            port,
            machine: machine.to_owned(),
            key,
            scratch,
        })
    }

    /// PUT one outbox record. `name` is `<ask-id>.json`.
    pub(crate) fn publish(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let path = format!("/v1/outbox/{}/{}", self.machine, name);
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
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock is before 1970")?
            .as_secs();
        let nonce = random_hex(16)?;
        let msg = format!("{method}\n{path}\n{}\n{ts}\n{nonce}\n", sha_hex(body));
        let sig = self.sign(msg.as_bytes())?;
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\
             X-Harness-Key-Id: {}\r\nX-Harness-Timestamp: {ts}\r\n\
             X-Harness-Nonce: {nonce}\r\nX-Harness-Signature: {}\r\n\r\n",
            self.host,
            self.port,
            body.len(),
            self.machine,
            hex(sig.as_bytes())
        );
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
        let mut raw = Vec::new();
        s.take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut raw)
            .context("unreachable: reading the relay response failed")?;
        if raw.len() > MAX_RESPONSE {
            bail!("relay response exceeds {MAX_RESPONSE} bytes");
        }
        parse_response(&raw)
    }

    fn sign(&self, msg: &[u8]) -> Result<String> {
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
                    MACHINE_NS.as_ref(),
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

fn parse_url(url: &str) -> Result<(String, u16)> {
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        anyhow!(
            "relay URL {url:?} refused: only http:// is spoken (TLS belongs to the reverse proxy)"
        )
    })?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ']) {
        bail!("relay URL {url:?} must be http://host[:port] with no path, query or userinfo");
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (
            h,
            p.parse::<u16>()
                .map_err(|_| anyhow!("relay URL {url:?} has a bad port"))?,
        ),
        _ => (rest, 80),
    };
    if host.is_empty() {
        bail!("relay URL {url:?} has no host");
    }
    Ok((host.to_owned(), port))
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

fn random_hex(n: usize) -> Result<String> {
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
