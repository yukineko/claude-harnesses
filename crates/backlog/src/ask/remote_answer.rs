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

/// One selectable answer of an ask (`ask park --options-file`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AskOption {
    pub label: String,
    pub description: String,
}

/// Lowercase hex SHA-256 of the question followed by, per option in order,
/// `"\n" + label + "\x1f" + description` (spec §4.4: what the human saw).
pub(crate) fn question_fp(question: &str, options: &[AskOption]) -> String {
    let opts: Vec<(&str, &str)> = options
        .iter()
        .map(|o| (o.label.as_str(), o.description.as_str()))
        .collect();
    harness_core::remote_sig::question_fp(question, &opts)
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

use harness_core::remote_sig::{parse_payload, Payload, KEYS};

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
use harness_core::remote_sig::read_nonces;

fn append_nonce(path: &Path, p: &Payload) -> Result<()> {
    // The per-user dir is no longer created by `remote enroll` (the root
    // store moved), so create it here.
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .context("the used-nonce store (nonces) cannot be written")?;
    }
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .context("the used-nonce store (nonces) cannot be written")?;
    f.write_all(format!("{}\t{}\t{}\n", p.nonce, p.ask_id, p.answer).as_bytes())
        .and_then(|()| f.sync_all())
        .context("the used-nonce store (nonces) cannot be written")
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
    // One verifier (harness_core::remote_sig, also used by `fde remote-apply`):
    // signature, revocation, trust, machine, time.
    let remote = harness_core::remote_sig::remote_dir()?;
    let p = harness_core::remote_sig::verify_answer(
        answer_file,
        &remote,
        harness_core::remote_sig::MachineCheck::Required,
    )?
    .payload;

    let _lock = if verify_only {
        None
    } else {
        Some(Lock::acquire(asks.join(".apply-signed.lock"))?)
    };
    // Nonces are per-user state (spec §14.2), not part of the root store.
    let nonce_path = harness_core::remote_sig::user_remote_dir()?.join("nonces");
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
