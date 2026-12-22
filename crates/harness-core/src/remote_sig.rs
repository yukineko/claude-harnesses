//! The one verifier of a signed remote answer (docs/specs/remote-coordination.md
//! §4.3, §4.4, R1-R3, R9), shared by `backlog ask apply-signed|verify-signed`
//! and `fde remote-apply` so that neither has to ask the other (or a
//! PATH-resolved binary) whether a signature holds.
//!
//! The answer file is JSON `{"payload": "<answer-v1 text>", "signature":
//! "<armored SSHSIG>"}`. The signature is checked with `ssh-keygen -Y verify`
//! (namespace [`NAMESPACE`], allowed signers `<remote>/trusted-keys`); its EXIT
//! STATUS decides, never its text. `ssh-keygen` is invoked by ABSOLUTE path
//! ([`ssh_keygen_path`]), never resolved through `PATH`, so a shim earlier on
//! `PATH` cannot stand in for it.
//!
//! Fail-closed (CLAUDE.md §3): every input that cannot be determined (clock,
//! unreadable key / machine-id / nonce store / answer file, `ssh-keygen`
//! missing or failing) is an `Err`; there is no `Ok` that means "could not
//! check".

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// SSH namespace an answer signature is bound to (kind separation, D1).
pub const NAMESPACE: &str = "harness-answer-v1@yukineko";

/// Fixed locations `ssh-keygen` is looked up in. `PATH` is never consulted.
const SSH_KEYGEN_CANDIDATES: [&str; 3] = [
    "/usr/bin/ssh-keygen",
    "/usr/local/bin/ssh-keygen",
    "/opt/homebrew/bin/ssh-keygen",
];

/// The env value of a test seam. Present only under feature `test-grant-dir`
/// (spec §14.6); a production build never reads the environment here.
#[cfg(feature = "test-grant-dir")]
fn seam(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}
#[cfg(not(feature = "test-grant-dir"))]
fn seam(_name: &str) -> Option<std::ffi::OsString> {
    None
}

/// The uid that counts as "root" for the store's owner checks and for the
/// "is this an enroll run by root" test: 0, or the seam uid under the feature.
/// A seam value that does not parse is NOT silently 0 (that would be a
/// permissive reading): it maps to `u32::MAX`, which no file satisfies.
pub fn trust_root_uid() -> u32 {
    match seam("HARNESS_TEST_TRUST_OWNER_UID") {
        None => 0,
        Some(v) => v.to_str().and_then(|s| s.parse().ok()).unwrap_or(u32::MAX),
    }
}

/// Whether this process runs as the trust root (effective uid equals
/// [`trust_root_uid`]). `backlog remote enroll|revoke` refuse unless true.
pub fn running_as_trust_root() -> bool {
    // SAFETY: geteuid(2) takes no arguments, cannot fail and touches no memory.
    let euid = unsafe { libc::geteuid() };
    euid == trust_root_uid()
}

/// Owners accepted for `ssh-keygen`: always uid 0; under the seam also the
/// seam uid (test files are owned by the test user).
fn keygen_owner_ok(uid: u32) -> bool {
    uid == 0 || (seam("HARNESS_TEST_TRUST_OWNER_UID").is_some() && uid == trust_root_uid())
}

/// Refuse unless `path` (checked with `lstat`, so a symlink is refused) is a
/// regular file owned by root and not group/world writable. Spec §14.3.
pub fn ssh_keygen_check(path: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let hint = format!(
        "ssh-keygen at {p} must be root-owned, not group/world-writable and not a symlink; \
         run: sudo chown root {p} && sudo chmod 0755 {p}",
        p = path.display()
    );
    let m = std::fs::symlink_metadata(path).map_err(|e| {
        anyhow!(
            "ssh-keygen {} cannot be inspected ({e}); {hint}",
            path.display()
        )
    })?;
    if m.file_type().is_symlink() || !m.file_type().is_file() {
        bail!(
            "ssh-keygen {} is a symlink or not a regular file; {hint}",
            path.display()
        );
    }
    if !keygen_owner_ok(m.uid()) {
        bail!(
            "ssh-keygen {} is owned by uid {}; {hint}",
            path.display(),
            m.uid()
        );
    }
    if m.mode() & 0o022 != 0 {
        bail!(
            "ssh-keygen {} is group/world-writable; {hint}",
            path.display()
        );
    }
    // R9 I8 (spec §14.7): the file's own owner/mode proves nothing when a
    // non-root user can rename or replace it through a writable ancestor.
    // Every directory between the trust anchor (exempt) and the candidate's
    // parent must be a real, root-owned, non-g/o-writable directory.
    let Some(parent) = path.parent() else {
        bail!(
            "ssh-keygen {} has no parent directory to verify; {hint}",
            path.display()
        );
    };
    let mut problems: ChainProblems = Vec::new();
    // A candidate outside the (seam) anchor is walked from `/`: the chain is
    // still fully verified, never skipped. In production the anchor is `/`.
    let anchor = trust_anchor();
    let anchor = if parent.starts_with(&anchor) {
        anchor
    } else {
        PathBuf::from("/")
    };
    walk_dir_chain(parent, &anchor, &keygen_owner_ok, &mut problems);
    if !problems.is_empty() {
        let mut fixes = String::new();
        let mut msg = format!(
            "ssh-keygen {}: its parent directory chain is not safely root-owned:",
            path.display()
        );
        for (p, _, why) in &problems {
            msg.push_str(&format!("\n  {} {why}", p.display()));
            fixes.push_str(&format!(
                "\n  sudo chown root {p} && sudo chmod go-w {p}",
                p = p.display()
            ));
        }
        bail!("{msg}\nrun:{fixes}\n(or use a root-owned ssh-keygen such as /usr/bin/ssh-keygen); {hint}");
    }
    Ok(())
}

/// The absolute path of `ssh-keygen`: the first fixed candidate that is a
/// regular file AND passes [`ssh_keygen_check`]. None passing = refusal.
pub fn ssh_keygen_path() -> Result<PathBuf> {
    let single;
    let candidates: Vec<&str> = match seam("HARNESS_TEST_SSH_KEYGEN") {
        Some(p) => {
            single = p.to_string_lossy().into_owned();
            vec![single.as_str()]
        }
        None => SSH_KEYGEN_CANDIDATES.to_vec(),
    };
    let mut refusals = Vec::new();
    for c in candidates {
        if !matches!(std::fs::metadata(c), Ok(m) if m.is_file()) {
            continue;
        }
        match ssh_keygen_check(Path::new(c)) {
            Ok(()) => return Ok(PathBuf::from(c)),
            Err(e) => refusals.push(format!("{e:#}")),
        }
    }
    if refusals.is_empty() {
        bail!(
            "ssh-keygen was not found at any of {SSH_KEYGEN_CANDIDATES:?} (PATH is not consulted)"
        )
    }
    bail!(
        "no ssh-keygen candidate is trustworthy: {}",
        refusals.join(" | ")
    )
}

/// Run `ssh-keygen` (absolute path), optionally feeding `stdin`. Returns the
/// full output; the caller decides on the EXIT STATUS.
pub fn run_ssh_keygen(
    args: &[&std::ffi::OsStr],
    stdin: Option<&[u8]>,
) -> Result<std::process::Output> {
    let mut child = Command::new(ssh_keygen_path()?)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("ssh-keygen could not be started")?;
    if let (Some(data), Some(mut si)) = (stdin, child.stdin.take()) {
        si.write_all(data).context("write to ssh-keygen")?;
    }
    child
        .wait_with_output()
        .context("ssh-keygen did not finish")
}

/// `SHA256:` + 43 base64 characters (the `ssh-keygen -lf` form).
pub fn valid_fingerprint(f: &str) -> bool {
    f.strip_prefix("SHA256:").is_some_and(|b| {
        b.len() == 43
            && b.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
    })
}

/// The first `SHA256:...` token of ssh-keygen's text output, if it is a
/// well-formed fingerprint.
pub fn fingerprint_in(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|t| t.starts_with("SHA256:"))
        .filter(|t| valid_fingerprint(t))
        .map(str::to_owned)
}

/// The revoked fingerprints of `<dir>/revoked-keys`. Absent file = none
/// revoked; unreadable or malformed = error (callers refuse).
pub fn load_revoked(dir: &Path) -> Result<Vec<String>> {
    let path = dir.join("revoked-keys");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("{} cannot be read", path.display())),
    };
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !valid_fingerprint(line) {
            bail!("the revocation list (revoked-keys) is malformed");
        }
        out.push(line.to_owned());
    }
    Ok(out)
}

/// A parsed answer-v1 payload.
#[derive(Debug, Clone)]
pub struct Payload {
    pub ask_id: String,
    pub question_fp: String,
    pub answer: String,
    pub target_machine: String,
    pub nonce: String,
    pub issued_at: i64,
    pub expires_at: i64,
}

/// Payload keys after the `answer-v1` line, in the exact order they must appear.
pub const KEYS: [&str; 7] = [
    "ask-id",
    "question-fp",
    "answer",
    "target-machine",
    "nonce",
    "issued_at",
    "expires_at",
];

/// Parse an answer-v1 payload (strict: order, one trailing newline, no empty
/// field, no whitespace in the nonce).
pub fn parse_payload(text: &str) -> Result<Payload> {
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

/// Lowercase hex SHA-256 of the question followed by, per `(label,
/// description)` option in order, `"\n" + label + "\x1f" + description` (spec
/// §4.4: what the human saw).
pub fn question_fp(question: &str, options: &[(&str, &str)]) -> String {
    let mut pre = question.to_owned();
    for (label, description) in options {
        pre.push('\n');
        pre.push_str(label);
        pre.push('\x1f');
        pre.push_str(description);
    }
    Sha256::digest(pre.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The ACCOUNT home (passwd database), never `$HOME`, which the model
/// controls. Under the `test-grant-dir` feature only, a non-empty
/// `FDE_TEST_GRANT_HOME` stands for it. `None` = undeterminable = refusal.
pub fn account_home() -> Option<PathBuf> {
    #[cfg(feature = "test-grant-dir")]
    if let Some(h) = std::env::var_os("FDE_TEST_GRANT_HOME").filter(|h| !h.is_empty()) {
        return Some(h.into());
    }
    crate::config::account_home()
}

/// The system trust-store location, a per-OS CONSTANT (spec §14.2, §14.7):
/// macOS `/private/etc/harness/remote` (the real path behind the `/etc`
/// symlink, so the chain check needs no symlink allowance), elsewhere
/// `/etc/harness/remote`. Root-owned; the user cannot write it.
#[cfg(target_os = "macos")]
const SYSTEM_REMOTE_DIR: &str = "/private/etc/harness/remote";
#[cfg(not(target_os = "macos"))]
const SYSTEM_REMOTE_DIR: &str = "/etc/harness/remote";

/// The root-owned trust store (`trusted-keys`, `revoked-keys`, `machine-id`).
/// Under feature `test-grant-dir` a non-empty `HARNESS_TEST_TRUST_DIR` stands
/// for it.
pub fn remote_dir() -> Result<PathBuf> {
    if let Some(d) = seam("HARNESS_TEST_TRUST_DIR") {
        return Ok(d.into());
    }
    Ok(PathBuf::from(SYSTEM_REMOTE_DIR))
}

/// `<account home>/.harness/remote`: per-user state that must stay writable
/// by the user (`nonces`, `machine-key`, relay scratch, inbox/outbox). NOT a
/// trust root.
pub fn user_remote_dir() -> Result<PathBuf> {
    account_home()
        .map(|h| h.join(".harness").join("remote"))
        .ok_or_else(|| {
            anyhow!(
                "the account home cannot be determined, so the user remote state cannot be located"
            )
        })
}

/// `(path, is_dir, why)` refusals collected by the chain walkers.
type ChainProblems = Vec<(PathBuf, bool, String)>;

/// The trust anchor: `/`, or `HARNESS_TEST_TRUST_ANCHOR` under the feature.
/// Shared by the trust store and the `ssh-keygen` parent-chain check. The
/// anchor itself is exempt from the checks.
fn trust_anchor() -> PathBuf {
    seam("HARNESS_TEST_TRUST_ANCHOR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `lstat` one node: it must exist, not be a symlink, be a directory
/// (`is_dir`) or regular file, be owned per `owner_ok` and not be
/// group/world-writable (a sticky bit does not excuse that). Pushes every
/// reason onto `problems`; returns whether the node is clean.
fn check_chain_node(
    p: &Path,
    is_dir: bool,
    owner_ok: &dyn Fn(u32) -> bool,
    problems: &mut ChainProblems,
) -> bool {
    use std::os::unix::fs::MetadataExt;
    let m = match std::fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) => {
            problems.push((p.to_owned(), is_dir, format!("cannot be inspected ({e})")));
            return false;
        }
    };
    let ft = m.file_type();
    if ft.is_symlink() {
        problems.push((p.to_owned(), is_dir, "is a symlink".into()));
        return false;
    }
    if is_dir != ft.is_dir() || (!is_dir && !ft.is_file()) {
        problems.push((p.to_owned(), is_dir, "is not the expected file type".into()));
        return false;
    }
    let mut ok = true;
    if !owner_ok(m.uid()) {
        problems.push((p.to_owned(), is_dir, format!("is owned by uid {}", m.uid())));
        ok = false;
    }
    if m.mode() & 0o022 != 0 {
        problems.push((p.to_owned(), is_dir, "is group/world-writable".into()));
        ok = false;
    }
    ok
}

/// Check every directory strictly below `anchor` down to and including `dir`
/// with [`check_chain_node`]. A component that cannot be inspected, or a
/// non-normal component, ends the walk (returns `false`); `dir` not under
/// `anchor` is a refusal. Returns `true` only when every component was
/// inspected (it may still have pushed problems).
fn walk_dir_chain(
    dir: &Path,
    anchor: &Path,
    owner_ok: &dyn Fn(u32) -> bool,
    problems: &mut ChainProblems,
) -> bool {
    use std::path::Component;
    let Ok(rel) = dir.strip_prefix(anchor) else {
        problems.push((
            dir.to_owned(),
            true,
            format!("is not under the trust anchor {}", anchor.display()),
        ));
        return false;
    };
    let mut cur = anchor.to_path_buf();
    for c in rel.components() {
        match c {
            Component::Normal(n) => cur.push(n),
            _ => {
                problems.push((dir.to_owned(), true, "has a non-normal component".into()));
                return false;
            }
        }
        let before = problems.len();
        check_chain_node(&cur, true, owner_ok, problems);
        if problems[before..]
            .iter()
            .any(|(_, _, w)| w.starts_with("cannot"))
        {
            return false;
        }
    }
    true
}

/// Check every component from the anchor (`/`; the seam anchor under the
/// feature, itself exempt) down to `dir`, then each store file, and refuse
/// with the exact `sudo` fix unless all are root-owned, not group/world
/// writable, not symlinks, and of the right type (spec §14.3). `trusted-keys`
/// is required; `revoked-keys` and `machine-id` are checked only when present.
/// Any stat error is a refusal.
pub fn trust_store_check(dir: &Path) -> Result<()> {
    let root = trust_root_uid();
    let anchor = trust_anchor();
    let owner_ok = |u: u32| u == root;
    let mut problems: ChainProblems = Vec::new();
    match dir.strip_prefix(&anchor) {
        Err(_) => problems.push((
            dir.to_owned(),
            true,
            format!("is not under the trust anchor {}", anchor.display()),
        )),
        Ok(_) => {
            let walked = walk_dir_chain(dir, &anchor, &owner_ok, &mut problems);
            if walked {
                for (name, required) in [
                    ("trusted-keys", true),
                    ("revoked-keys", false),
                    ("machine-id", false),
                ] {
                    let f = dir.join(name);
                    if !required
                        && matches!(std::fs::symlink_metadata(&f), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
                    {
                        continue;
                    }
                    check_chain_node(&f, false, &owner_ok, &mut problems);
                }
            }
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    let d = dir.display();
    let mut msg =
        String::from("the trust store is not safely root-owned, so no signature is trusted:");
    let mut fixes = String::new();
    for (p, is_dir, why) in &problems {
        msg.push_str(&format!("\n  {} {why}", p.display()));
        let mode = if *is_dir { "0755" } else { "0644" };
        fixes.push_str(&format!(
            "\n  sudo chown root {p}\n  sudo chmod {mode} {p}",
            p = p.display()
        ));
    }
    bail!(
        "{msg}\nfix it as a human with sudo (a symlink or wrong type must be removed first with sudo rm):{fixes}\n  \
         sudo mkdir -p {d} && sudo chown root {d} && sudo chmod 0755 {d}\n  \
         sudo backlog remote enroll --kind answer --key-file <key.pub> --fingerprint <SHA256:...>"
    )
}

/// `<account home>/.backlog/asks`, the machine-wide ask store that signed
/// answers are applied against.
pub fn asks_dir() -> Result<PathBuf> {
    account_home()
        .map(|h| h.join(".backlog").join("asks"))
        .ok_or_else(|| {
            anyhow!("the account home cannot be determined, so the ask store cannot be located")
        })
}

/// Seconds since the epoch; an unreadable or out-of-range clock = refusal.
pub fn now_unix() -> Result<i64> {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| anyhow!("the clock cannot be read: {e}"))?;
    i64::try_from(d.as_secs()).map_err(|_| anyhow!("the clock is out of range"))
}

#[derive(Deserialize)]
struct AnswerFile {
    payload: String,
    signature: String,
}

/// A verified answer: the signature, trust, machine and time checks all held.
/// (The ask record, the question-fp and the nonce store are the caller's.)
pub struct Verified {
    pub payload: Payload,
    pub raw_payload: String,
}

fn scratch_dir(tag: &str) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| anyhow!("clock: {e}"))?
            .as_nanos()
    ));
    std::fs::create_dir(&dir).with_context(|| format!("create {}", dir.display()))?;
    Ok(dir)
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
    let dir = scratch_dir("harness-remote-sig-rev")?;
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
    let dir = scratch_dir("harness-remote-sig")?;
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

/// How `target-machine` is checked against `<remote>/machine-id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineCheck {
    /// The machine-id must exist, be readable and equal the payload's.
    /// (`backlog ask apply-signed`, which owns enrollment.)
    Required,
    /// A machine-id that does not exist is not checked; one that exists must
    /// be readable, non-empty and equal (`fde remote-apply`, a second check
    /// behind backlog's `Required` one).
    IfEnrolled,
}

/// Verify the answer file `answer_file` against the trust store `remote`
/// (normally [`remote_dir`]): unsigned, revoked signer, signature outside
/// trusted-keys, wrong machine, issued in the future or expired are all `Err`.
pub fn verify_answer(answer_file: &Path, remote: &Path, machine: MachineCheck) -> Result<Verified> {
    // Spec §14.3: the store is inspected BEFORE any answer byte is read.
    trust_store_check(remote)?;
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

    reject_revoked(remote, &af.payload, &af.signature)?;
    let trusted = remote.join("trusted-keys");
    let meta = std::fs::metadata(&trusted).context("trusted-keys cannot be read")?;
    if !meta.is_file() || meta.len() == 0 {
        bail!("trusted-keys is not a non-empty file");
    }
    verify_signature(&trusted, &af.payload, &af.signature)?;

    match std::fs::read_to_string(remote.join("machine-id")) {
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound && machine == MachineCheck::IfEnrolled => {}
        r => {
            let text = r.context("this machine's id (machine-id) cannot be read")?;
            let machine = text
                .lines()
                .next()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .ok_or_else(|| anyhow!("this machine's id is empty"))?;
            if p.target_machine != machine {
                bail!("the answer targets another machine");
            }
        }
    }

    let now = now_unix()?;
    if p.issued_at > now {
        bail!("issued_at is in the future");
    }
    if p.expires_at <= now || p.expires_at <= p.issued_at {
        bail!("the answer has expired");
    }
    Ok(Verified {
        payload: p,
        raw_payload: af.payload,
    })
}

/// The used-nonce store `<remote>/nonces`: append-only, one
/// `nonce<TAB>ask-id<TAB>answer` line per applied answer. Missing file = no
/// nonce used yet; anything unreadable or malformed is a refusal.
pub fn read_nonces(path: &Path) -> Result<Vec<(String, String, String)>> {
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

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "answer-v1\nask-id: a\nquestion-fp: f\nanswer: x\ntarget-machine: m\nnonce: n\nissued_at: 1\nexpires_at: 2\n";

    #[test]
    fn parses_the_canonical_payload() {
        let p = parse_payload(GOOD).unwrap();
        assert_eq!(
            (p.ask_id.as_str(), p.nonce.as_str(), p.expires_at),
            ("a", "n", 2)
        );
    }

    #[test]
    fn refuses_malformed_payloads() {
        assert!(parse_payload("").is_err());
        assert!(parse_payload(&GOOD.replace("nonce: n", "nonce: ")).is_err());
        assert!(parse_payload(&format!("{GOOD}extra\n")).is_err());
        assert!(parse_payload(&GOOD.replace("issued_at: 1", "issued_at: x")).is_err());
    }

    #[test]
    fn missing_answer_file_is_a_refusal() {
        let d = std::env::temp_dir();
        let r = verify_answer(&d.join("no-such-answer.json"), &d, MachineCheck::Required);
        assert!(r.is_err());
    }

    #[test]
    fn fingerprint_shapes() {
        let fp = format!("SHA256:{}", "A".repeat(43));
        assert_eq!(fingerprint_in(&format!("x {fp} y")), Some(fp));
        assert_eq!(fingerprint_in("SHA256:short"), None);
    }
}
