//! `backlog ask apply-signed` — apply an OpenSSH-signed human answer to an open
//! ask after verifying it LOCALLY (docs/specs/remote-coordination.md §4.3,
//! §4.4, R1; D10: the CLI may be model-callable because it accepts only signed
//! input). No network.
//!
//! The answer file is JSON `{"payload": "<answer-v1 text>", "signature":
//! "<armored SSHSIG>"}`. The payload is eight `key: value` lines in this exact
//! order: `answer-v1`, `ask-id`, `question-fp`, `answer`, `target-machine`,
//! `nonce`, `issued_at`, `expires_at`. The signature is checked with
//! `ssh-keygen -Y verify` (namespace [`NAMESPACE`], allowed signers
//! `$HOME/.harness/remote/trusted-keys`); its EXIT STATUS decides, never its
//! text. Every check runs before anything is written, and the single write goes
//! through the ask store's atomic writer under an exclusive lock file.
//!
//! Fail-closed (CLAUDE.md §3): any input that cannot be determined (clock,
//! unreadable key/machine-id/answer file, `ssh-keygen` missing or failing) is a
//! refusal with a non-zero exit, and the ask record is left byte-identical.
//!
//! Replay (R2): under the same lock as the record write, the nonce store is
//! read and checked, the nonce appended, and only then the record written. An
//! identical replay (same nonce, same ask, ask already answered with that
//! answer) prints "replay" and writes nothing; a nonce used for anything else
//! is refused.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::remote_trust::{fingerprint_in, load_revoked, run_ssh_keygen};

/// A validly signed answer was refused because the ask is no longer open.
/// Typed so `remote sync` can tell "superseded" (R9) from other refusals
/// without matching message text.
#[derive(Debug)]
pub(crate) struct AskNotOpen {
    pub(crate) status: String,
}

impl std::fmt::Display for AskNotOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the ask is not open (status: {}); an earlier answer is kept",
            self.status
        )
    }
}

impl std::error::Error for AskNotOpen {}

/// The OpenSSH signature namespace an answer must be signed under.
pub(crate) const NAMESPACE: &str = "harness-answer-v1@yukineko";

/// One selectable answer of an ask (`ask park --options-file`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AskOption {
    pub label: String,
    pub description: String,
}

/// Lowercase hex SHA-256 of the question followed by, per option in order,
/// `"\n" + label + "\x1f" + description` (spec §4.4: what the human saw).
pub(crate) fn question_fp(question: &str, options: &[AskOption]) -> String {
    let mut pre = question.to_owned();
    for o in options {
        pre.push('\n');
        pre.push_str(&o.label);
        pre.push('\x1f');
        pre.push_str(&o.description);
    }
    Sha256::digest(pre.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Parse and validate an `--options-file` (JSON `[{label, description}]`).
pub(crate) fn read_options(path: &Path) -> Result<Vec<AskOption>> {
    let bytes = std::fs::read(path).with_context(|| format!("options file {}", path.display()))?;
    let opts: Vec<AskOption> = serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "options file {} is not a JSON [{{label, description}}]",
            path.display()
        )
    })?;
    if opts.is_empty() {
        bail!("options file {} lists no options", path.display());
    }
    for (i, o) in opts.iter().enumerate() {
        if o.label.trim().is_empty() {
            bail!("option {i} has an empty label");
        }
        if o.label.chars().any(char::is_control) {
            bail!("option {i} label contains a tab or control character");
        }
        if opts[..i].iter().any(|p| p.label == o.label) {
            bail!("option label {:?} appears twice", o.label);
        }
    }
    Ok(opts)
}

#[derive(Deserialize)]
struct AnswerFile {
    payload: String,
    signature: String,
}

struct Payload {
    ask_id: String,
    question_fp: String,
    answer: String,
    target_machine: String,
    nonce: String,
    issued_at: i64,
    expires_at: i64,
}

const KEYS: [&str; 7] = [
    "ask-id",
    "question-fp",
    "answer",
    "target-machine",
    "nonce",
    "issued_at",
    "expires_at",
];

/// The canonical answer-v1 text, the inverse of [`parse_payload`] (same
/// [`KEYS`] order; the human-side `remote answer` signs exactly this). The
/// result is re-parsed before it is returned, so a value the verifier would
/// reject (empty field, newline in the label, ...) is refused here.
pub(crate) fn build_payload(
    ask_id: &str,
    question_fp: &str,
    answer: &str,
    target_machine: &str,
    nonce: &str,
    issued_at: i64,
    expires_at: i64,
) -> Result<String> {
    let vals = [
        ask_id.to_owned(),
        question_fp.to_owned(),
        answer.to_owned(),
        target_machine.to_owned(),
        nonce.to_owned(),
        issued_at.to_string(),
        expires_at.to_string(),
    ];
    let mut text = String::from("answer-v1\n");
    for (k, v) in KEYS.iter().zip(&vals) {
        text.push_str(&format!("{k}: {v}\n"));
    }
    let p = parse_payload(&text).context("refusing to build an unparseable answer-v1 payload")?;
    if p.ask_id != ask_id
        || p.question_fp != question_fp
        || p.answer != answer
        || p.target_machine != target_machine
        || p.nonce != nonce
        || p.issued_at != issued_at
        || p.expires_at != expires_at
    {
        bail!("answer-v1 payload does not round-trip (a field contains a newline?)");
    }
    Ok(text)
}

fn parse_payload(text: &str) -> Result<Payload> {
    let mut lines = text.split('\n');
    if lines.next() != Some("answer-v1") {
        bail!("payload is not an answer-v1 message");
    }
    let mut vals: Vec<&str> = Vec::new();
    for key in &KEYS {
        let line = lines
            .next()
            .ok_or_else(|| anyhow!("payload is missing the {key} line"))?;
        let rest = line
            .strip_prefix(key)
            .and_then(|r| r.strip_prefix(": "))
            .ok_or_else(|| anyhow!("payload line for {key} is malformed"))?;
        vals.push(rest);
    }
    // Exactly one trailing newline, nothing after it.
    if lines.next() != Some("") || lines.next().is_some() {
        bail!("payload has trailing content");
    }
    if vals.iter().any(|v| v.is_empty()) {
        bail!("payload has an empty field");
    }
    if vals[4].chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("payload nonce contains whitespace or control characters");
    }
    let int = |s: &str, what: &str| -> Result<i64> {
        s.parse::<i64>()
            .map_err(|e| anyhow!("payload {what} is not an integer: {e}"))
    };
    Ok(Payload {
        ask_id: vals[0].to_owned(),
        question_fp: vals[1].to_owned(),
        answer: vals[2].to_owned(),
        target_machine: vals[3].to_owned(),
        nonce: vals[4].to_owned(),
        issued_at: int(vals[5], "issued_at")?,
        expires_at: int(vals[6], "expires_at")?,
    })
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME is unset, so trusted-keys cannot be located"))
}

/// Refuse a signature made by a revoked key (R3). The revocation list is read
/// first (present but unreadable = refuse; absent = none revoked). The signer's
/// fingerprint comes from `ssh-keygen -Y check-novalidate` (exit status
/// checked, no trust decision); a fingerprint that cannot be read is a refusal.
fn reject_revoked(remote: &Path, payload: &str, signature: &str) -> Result<()> {
    let revoked = load_revoked(remote)?;
    if revoked.is_empty() {
        return Ok(());
    }
    let dir = std::env::temp_dir().join(format!(
        "backlog-apply-signed-rev-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| anyhow!("clock: {e}"))?
            .as_nanos()
    ));
    std::fs::create_dir(&dir).with_context(|| format!("create {}", dir.display()))?;
    let result = (|| -> Result<()> {
        let sig = dir.join("answer.sig");
        std::fs::write(&sig, signature).context("write signature file")?;
        let out = run_ssh_keygen(
            &[
                "-Y".as_ref(),
                "check-novalidate".as_ref(),
                "-n".as_ref(),
                NAMESPACE.as_ref(),
                "-s".as_ref(),
                sig.as_os_str(),
            ],
            Some(payload.as_bytes()),
        )?;
        if !out.status.success() {
            bail!(
                "the signature is unreadable, so the signer cannot be checked against revoked-keys"
            );
        }
        let fp = fingerprint_in(&String::from_utf8_lossy(&out.stdout))
            .ok_or_else(|| anyhow!("the signer's fingerprint cannot be determined"))?;
        if revoked.contains(&fp) {
            bail!("the signing key {fp} is revoked");
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Verify `signature` over `payload` against `trusted` (allowed_signers).
/// Only a zero exit status of both `find-principals` and `verify` is a pass.
fn verify_signature(trusted: &Path, payload: &str, signature: &str) -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "backlog-apply-signed-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| anyhow!("clock: {e}"))?
            .as_nanos()
    ));
    std::fs::create_dir(&dir).with_context(|| format!("create {}", dir.display()))?;
    let result = (|| -> Result<()> {
        let sig = dir.join("answer.sig");
        std::fs::write(&sig, signature).context("write signature file")?;
        let found = run_ssh_keygen(
            &[
                "-Y".as_ref(),
                "find-principals".as_ref(),
                "-f".as_ref(),
                trusted.as_os_str(),
                "-s".as_ref(),
                sig.as_os_str(),
            ],
            None,
        )?;
        if !found.status.success() {
            bail!("the signing key is not in trusted-keys (or the signature is unreadable)");
        }
        let principals = String::from_utf8_lossy(&found.stdout).into_owned();
        let principal = principals
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .ok_or_else(|| anyhow!("no trusted principal matches the signature"))?
            .to_owned();
        let verified = run_ssh_keygen(
            &[
                "-Y".as_ref(),
                "verify".as_ref(),
                "-f".as_ref(),
                trusted.as_os_str(),
                "-I".as_ref(),
                principal.as_ref(),
                "-n".as_ref(),
                NAMESPACE.as_ref(),
                "-s".as_ref(),
                sig.as_os_str(),
            ],
            Some(payload.as_bytes()),
        )?;
        if !verified.status.success() {
            bail!("the signature does not verify against trusted-keys");
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Exclusive `flock(2)` on the lock file. The kernel drops the lock when the
/// holder dies, so a crashed apply can never block remote answers forever.
/// The file itself is never removed (removing it would let two holders lock
/// different inodes). A lock still held past the budget refuses.
struct Lock(std::fs::File);

impl Lock {
    fn acquire(path: PathBuf) -> Result<Lock> {
        use std::os::fd::AsRawFd;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("lock {}", path.display()))?;
        let start = Instant::now();
        loop {
            // SAFETY: `file` owns a valid open descriptor for this whole call.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                return Ok(Lock(file));
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::WouldBlock {
                return Err(e).with_context(|| format!("lock {}", path.display()));
            }
            if start.elapsed() > Duration::from_secs(5) {
                bail!("{} is held by another apply; retry later", path.display());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: valid descriptor; closing the file would release it anyway.
        let _ = unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Used-nonce store `$HOME/.harness/remote/nonces`: append-only, one
/// `nonce<TAB>ask-id<TAB>answer` line per applied answer. Missing file = no
/// nonce used yet; anything unreadable or malformed is a refusal.
fn read_nonces(path: &Path) -> Result<Vec<(String, String, String)>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).context("the used-nonce store (nonces) cannot be read"),
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 3 || f.iter().any(|x| x.is_empty()) {
            bail!("the used-nonce store (nonces) is malformed");
        }
        out.push((f[0].to_owned(), f[1].to_owned(), f[2].to_owned()));
    }
    Ok(out)
}

fn append_nonce(path: &Path, p: &Payload) -> Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .context("the used-nonce store (nonces) cannot be written")?;
    f.write_all(format!("{}\t{}\t{}\n", p.nonce, p.ask_id, p.answer).as_bytes())
        .and_then(|()| f.sync_all())
        .context("the used-nonce store (nonces) cannot be written")
}

fn now_unix() -> Result<i64> {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| anyhow!("the clock cannot be read: {e}"))?;
    i64::try_from(d.as_secs()).map_err(|_| anyhow!("the clock is out of range"))
}

/// The single ask record named `<ask_id>.json` under any slug of `asks`.
fn find_record(asks: &Path, ask_id: &str) -> Result<PathBuf> {
    if ask_id.contains(['/', '\\', '\0']) || ask_id == "." || ask_id == ".." {
        bail!("ask-id {ask_id:?} is not a record name");
    }
    let rd = std::fs::read_dir(asks).with_context(|| format!("read {}", asks.display()))?;
    let mut hits = Vec::new();
    for entry in rd {
        let dir = entry
            .with_context(|| format!("read {}", asks.display()))?
            .path();
        if !dir.is_dir() {
            continue;
        }
        let cand = dir.join(format!("{ask_id}.json"));
        match std::fs::symlink_metadata(&cand) {
            Ok(m) if m.is_file() => hits.push(cand),
            Ok(_) => bail!("{} is not a regular file", cand.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("stat {}", cand.display())),
        }
    }
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => bail!("no ask record {ask_id}"),
        _ => bail!("ask-id {ask_id} matches several records"),
    }
}

/// Entry point: verify `answer_file` and, only if everything holds, mark the
/// named ask answered.
pub(crate) fn apply_signed(
    asks: &Path,
    answer_file: &Path,
    write: impl Fn(&Path, &serde_json::Value) -> Result<()>,
) -> Result<()> {
    refused("apply-signed", run(asks, answer_file, write, false))
}

/// `ask verify-signed`: every check of [`apply_signed`] and none of its
/// effects (no lock, no nonce, no record write, no `fde`). The exit status is
/// the verdict; a nonce already used is refused. `fde remote-apply` re-runs
/// this while `apply-signed` holds the apply lock, so it must not take it.
pub(crate) fn verify_signed(asks: &Path, answer_file: &Path) -> Result<()> {
    refused("verify-signed", run(asks, answer_file, |_, _| Ok(()), true))
}

fn refused(verb: &str, r: Result<()>) -> Result<()> {
    r.map_err(|e| {
        // Same message as before; the typed cause is kept as a flag so
        // `remote sync` can still tell "ask not open" (R9 superseded).
        let not_open = e.chain().any(|c| c.downcast_ref::<AskNotOpen>().is_some());
        anyhow::Error::new(Refused {
            text: format!("backlog ask {verb} REFUSED: {e:#}"),
            not_open,
        })
    })
}

/// The refusal `apply_signed` returns. Displays exactly the CLI message.
#[derive(Debug)]
pub(crate) struct Refused {
    text: String,
    /// The cause was [`AskNotOpen`].
    pub(crate) not_open: bool,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Refused {}

fn run(
    asks: &Path,
    answer_file: &Path,
    write: impl Fn(&Path, &serde_json::Value) -> Result<()>,
    verify_only: bool,
) -> Result<()> {
    let raw = std::fs::read(answer_file)
        .with_context(|| format!("answer file {}", answer_file.display()))?;
    let af: AnswerFile = serde_json::from_slice(&raw).context("answer file is not valid")?;
    if af.signature.trim().is_empty() {
        bail!("the answer is unsigned");
    }
    let p = parse_payload(&af.payload)?;
    // The nonce store is TSV: a tab or control char in a stored field would
    // poison it for every later apply (review 7122 F10), so refuse before any
    // write.
    for v in [&p.ask_id, &p.answer, &p.nonce] {
        if v.chars().any(char::is_control) {
            bail!("the payload has a tab or control character in ask-id, answer or nonce");
        }
    }

    let remote = home()?.join(".harness").join("remote");
    reject_revoked(&remote, &af.payload, &af.signature)?;
    let trusted = remote.join("trusted-keys");
    let meta = std::fs::metadata(&trusted).context("trusted-keys cannot be read")?;
    if !meta.is_file() || meta.len() == 0 {
        bail!("trusted-keys is not a non-empty file");
    }
    verify_signature(&trusted, &af.payload, &af.signature)?;

    let machine = std::fs::read_to_string(remote.join("machine-id"))
        .context("this machine's id (machine-id) cannot be read")?;
    let machine = machine
        .lines()
        .next()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| anyhow!("this machine's id is empty"))?;
    if p.target_machine != machine {
        bail!("the answer targets another machine");
    }

    let now = now_unix()?;
    if p.issued_at > now {
        bail!("issued_at is in the future");
    }
    if p.expires_at <= now || p.expires_at <= p.issued_at {
        bail!("the answer has expired");
    }

    let _lock = if verify_only {
        None
    } else {
        Some(Lock::acquire(asks.join(".apply-signed.lock"))?)
    };
    let nonce_path = remote.join("nonces");
    let used = read_nonces(&nonce_path)?;
    if verify_only && used.iter().any(|(n, _, _)| *n == p.nonce) {
        bail!("the nonce was already used");
    }
    let path = find_record(asks, &p.ask_id)?;
    let mut rec: serde_json::Value = serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("read {}", path.display()))?,
    )
    .with_context(|| format!("ask record {} is not valid", path.display()))?;
    if let Some((_, ask, ans)) = used.iter().find(|(n, _, _)| *n == p.nonce) {
        if *ask == p.ask_id
            && *ans == p.answer
            && rec["status"].as_str() == Some("answered")
            && rec["answer"].as_str() == Some(p.answer.as_str())
        {
            println!(
                "replay: {} already answered with {:?}; nothing written",
                p.ask_id, p.answer
            );
            return Ok(());
        }
        bail!("the nonce was already used for another answer");
    }
    if rec["status"].as_str() != Some("open") {
        return Err(AskNotOpen {
            status: rec["status"].as_str().unwrap_or("unknown").to_owned(),
        }
        .into());
    }
    let question = rec["question"]
        .as_str()
        .ok_or_else(|| anyhow!("the ask record has no question"))?;
    let options: Vec<AskOption> = serde_json::from_value(rec["options"].clone())
        .context("the ask record has no usable options")?;
    let stored_fp = rec["question_fp"]
        .as_str()
        .ok_or_else(|| anyhow!("the ask record has no question_fp"))?;
    if question_fp(question, &options) != stored_fp {
        bail!("the ask record's question_fp does not match its question and options");
    }
    if p.question_fp != stored_fp {
        bail!("the signed question-fp is not the stored question and options");
    }
    if !options.iter().any(|o| o.label == p.answer) {
        bail!("the signed answer is not one of the stored options");
    }
    if verify_only {
        println!("verified: {} answered with {:?}", p.ask_id, p.answer);
        return Ok(());
    }
    // R9: a class ask's local effect (fde) comes first; its refusal leaves the
    // nonce unspent and the ask open and byte-identical.
    if super::class_apply::is_class_ask(question) {
        super::class_apply::run_fde_remote_apply(&p.ask_id, answer_file)?;
    }
    append_nonce(&nonce_path, &p)?;
    rec["status"] = serde_json::json!("answered");
    rec["answer"] = serde_json::json!(p.answer);
    write(&path, &rec)?;
    println!("applied: {} answered with {:?}", p.ask_id, p.answer);
    Ok(())
}
