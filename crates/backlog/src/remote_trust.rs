//! `backlog remote enroll|revoke|list` — the local trust store of
//! docs/specs/remote-coordination.md §4.1 / R3, consulted by
//! `backlog ask apply-signed`. No network.
//!
//! Files under `$HOME/.harness/remote/`:
//! - `trusted-keys`: an `allowed_signers` file. One line per key,
//!   `<fingerprint> namespaces="<ns>" <keytype> <base64>`. Kind separation (D1)
//!   is the SSH namespace: an answer key is bound to [`ANSWER_NS`], a machine
//!   key to [`MACHINE_NS`], so a machine key can never verify an answer.
//! - `revoked-keys`: tombstones, one fingerprint per line. Absent = nothing
//!   revoked; present but unreadable or malformed = the caller must refuse.
//!   A revoked fingerprint can never be enrolled again.
//!
//! Fail-closed (CLAUDE.md §3): the `--fingerprint` is mandatory and compared
//! with `ssh-keygen -lf` of the key file (exit status checked); the machine
//! cannot observe how an answer key is stored (spec D2), so an answer enroll
//! needs the human's attestation `--storage presence-required` — a
//! self-declared, unmeasured guarantee. Both stores are replaced atomically
//! (temp file + rename in the same directory).

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Args, Subcommand};

mod human;
mod relay;
mod sync;

/// Supplies, lazily and fallibly, what the R7 status snapshot is built from:
/// this project's queue with the ledger-derived claim view applied, and the
/// resolved `tasks.toml` path (wants.toml sits next to it). Lazy so the other
/// `remote` actions never need a resolvable store.
pub(crate) type StatusSource<'a> = &'a dyn Fn() -> Result<(Vec<crate::task::Task>, PathBuf)>;

/// Namespace an answer must be signed under (see `ask::remote_answer`).
pub(crate) const ANSWER_NS: &str = "harness-answer-v1@yukineko";
/// Namespace of machine keys: deliberately different from [`ANSWER_NS`].
pub(crate) const MACHINE_NS: &str = "harness-machine-v1@yukineko";

/// Arguments of `backlog remote`.
#[derive(Args, Debug)]
#[command(
    about = "Manage the local trust store for signed remote answers (remote-coordination R3)"
)]
pub struct RemoteArgs {
    #[command(subcommand)]
    action: RemoteAction,
}

#[derive(Subcommand, Debug)]
enum RemoteAction {
    /// Trust a public key (answer keys need `--storage presence-required`)
    Enroll {
        /// `answer` (a human's key) or `machine`
        #[arg(long)]
        kind: String,
        /// Path of the OpenSSH public key file
        #[arg(long)]
        key_file: PathBuf,
        /// Expected fingerprint (`SHA256:...`), compared with `ssh-keygen -lf`
        #[arg(long)]
        fingerprint: String,
        /// Human attestation that an answer key is stored presence-required
        #[arg(long)]
        storage: Option<String>,
    },
    /// Tombstone a fingerprint and drop it from the trusted keys
    Revoke {
        #[arg(long)]
        fingerprint: String,
    },
    /// List the active trusted keys (fingerprint and kind)
    List,
    /// Publish open asks to a transport directory and apply signed answers
    /// found there (remote-coordination R4)
    Sync {
        /// Directory standing in for the relay
        #[arg(long, conflicts_with = "relay", required_unless_present = "relay")]
        transport_dir: Option<PathBuf>,
        /// Relay URL: https://host[:port] (via system curl) or http://host[:port]
        /// (loopback only unless --allow-insecure-http)
        #[arg(long)]
        relay: Option<String>,
        /// CA bundle to trust for an https relay (curl --cacert)
        #[arg(long, requires = "relay")]
        relay_ca: Option<PathBuf>,
        /// Permit plain http:// to a non-loopback relay
        #[arg(long, requires = "relay")]
        allow_insecure_http: bool,
    },
    /// Human side (R8): list the asks machines published to the relay
    Asks(human::Conn),
    /// Human side (R8): sign an answer to one ask and submit it to the relay
    Answer(human::AnswerArgs),
}

/// The queue the R7 snapshot describes, read exactly as `backlog list` reads
/// it: this project's rows plus the live-lease claim view. Any failure is an
/// `Err` (no snapshot), never an empty queue.
fn status_inputs(
    location: &crate::config::StoreLocation,
) -> Result<(Vec<crate::task::Task>, PathBuf)> {
    let path = location.tasks_path().map_err(|why| anyhow!(why))?;
    let project = crate::read_project_scope(location, None, false, "remote sync")?;
    let leases = crate::live_lease_view(project.as_deref(), "remote sync")?;
    let mut tasks = crate::store::list(&path, None, project.as_deref(), None)?;
    crate::store::derive_claimed(&mut tasks, &leases);
    Ok((tasks, path))
}

pub(crate) fn run(args: &RemoteArgs, location: &crate::config::StoreLocation) -> Result<()> {
    match &args.action {
        RemoteAction::Asks(c) => {
            return human::asks(c).map_err(|e| anyhow!("backlog remote asks FAILED: {e:#}"))
        }
        RemoteAction::Answer(a) => {
            return human::answer(a).map_err(|e| anyhow!("backlog remote answer FAILED: {e:#}"))
        }
        _ => {}
    }
    let status_source = || status_inputs(location);
    let status_source: StatusSource<'_> = &status_source;
    if let RemoteAction::Sync {
        transport_dir,
        relay,
        relay_ca,
        allow_insecure_http,
    } = &args.action
    {
        let transport = match (transport_dir, relay) {
            (Some(d), None) => sync::Transport::Dir(d.clone()),
            (None, Some(u)) => sync::Transport::Relay(relay::RelayCfg {
                url: u.clone(),
                ca: relay_ca.clone(),
                allow_insecure_http: *allow_insecure_http,
            }),
            _ => {
                return Err(anyhow!(
                    "backlog remote sync needs exactly one of --transport-dir or --relay"
                ))
            }
        };
        return sync::run(&transport, status_source)
            .map_err(|e| anyhow!("backlog remote sync FAILED: {e:#}"));
    }
    run_in(&remote_dir()?, &args.action).map_err(|e| anyhow!("backlog remote REFUSED: {e:#}"))
}

fn run_in(dir: &Path, action: &RemoteAction) -> Result<()> {
    // Spec §14.4: the store is root-owned, so enroll/revoke need root. Refuse
    // before touching anything; `list` only reads.
    if matches!(
        action,
        RemoteAction::Enroll { .. } | RemoteAction::Revoke { .. }
    ) && !harness_core::remote_sig::running_as_trust_root()
    {
        let sub = if matches!(action, RemoteAction::Enroll { .. }) {
            "enroll"
        } else {
            "revoke"
        };
        bail!(
            "the trust store {} is root-owned; run this as root: `sudo backlog remote {sub} ...` \
             (nothing was written)",
            dir.display()
        );
    }
    match action {
        RemoteAction::Enroll {
            kind,
            key_file,
            fingerprint,
            storage,
        } => enroll(dir, kind, key_file, fingerprint, storage.as_deref()),
        RemoteAction::Revoke { fingerprint } => revoke(dir, fingerprint),
        RemoteAction::List => list(dir),
        RemoteAction::Sync { .. } | RemoteAction::Asks(_) | RemoteAction::Answer(_) => {
            bail!("sync/asks/answer are dispatched before the trust store is opened")
        }
    }
}

pub(crate) fn remote_dir() -> Result<PathBuf> {
    // The account home, never `$HOME` (review db30 G1); one resolver in core.
    harness_core::remote_sig::remote_dir()
}

/// Run `ssh-keygen`, optionally feeding `stdin`. Returns the full output; the
/// caller decides on the EXIT STATUS.
pub(crate) fn run_ssh_keygen(
    args: &[&std::ffi::OsStr],
    stdin: Option<&[u8]>,
) -> Result<std::process::Output> {
    // One implementation, absolute ssh-keygen path (harness_core::remote_sig).
    harness_core::remote_sig::run_ssh_keygen(args, stdin)
}

use harness_core::remote_sig::{fingerprint_in, valid_fingerprint};

/// Read a store file. `Ok(None)` only when it is absent; any other failure
/// (directory, permissions, non-UTF-8) is an error, never "empty".
fn read_store(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("{} cannot be read", path.display())),
    }
}

/// The revoked fingerprints. Absent file = none revoked; unreadable or
/// malformed = error (callers refuse).
pub(crate) fn load_revoked(dir: &Path) -> Result<Vec<String>> {
    let path = dir.join("revoked-keys");
    let Some(text) = read_store(&path)? else {
        return Ok(Vec::new());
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

/// Atomically replace `path` with `content` (temp file in the same directory,
/// fsync, rename).
fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("{} has no parent directory", path.display()))?;
    if !parent.exists() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("chmod 0755 {}", parent.display()))?;
    }
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("store"),
        std::process::id()
    ));
    let res = (|| -> Result<()> {
        let mut f =
            std::fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
            .with_context(|| format!("chmod 0644 {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// `ssh-keygen -lf KEY` for a file holding exactly one key; its fingerprint.
fn key_file_fingerprint(key_file: &Path) -> Result<String> {
    let out = run_ssh_keygen(&["-lf".as_ref(), key_file.as_os_str()], None)?;
    if !out.status.success() {
        bail!(
            "ssh-keygen -lf could not read {} as a public key",
            key_file.display()
        );
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let (Some(line), None) = (lines.next(), lines.next()) else {
        bail!("{} must hold exactly one public key", key_file.display());
    };
    fingerprint_in(line).ok_or_else(|| anyhow!("ssh-keygen printed no usable fingerprint"))
}

fn enroll(
    dir: &Path,
    kind: &str,
    key_file: &Path,
    fingerprint: &str,
    storage: Option<&str>,
) -> Result<()> {
    let ns = match kind {
        "answer" => ANSWER_NS,
        "machine" => MACHINE_NS,
        other => bail!("unknown --kind {other:?} (answer or machine)"),
    };
    if !valid_fingerprint(fingerprint) {
        bail!("--fingerprint is not a SHA256:<base64> fingerprint");
    }
    if kind == "answer" && storage != Some("presence-required") {
        bail!(
            "an answer key needs the attestation --storage presence-required; its storage cannot \
             be measured, so without it the key is not enrolled"
        );
    }
    let actual = key_file_fingerprint(key_file)?;
    if actual != fingerprint {
        bail!("--fingerprint does not match the key file (actual {actual})");
    }
    let text = std::fs::read_to_string(key_file)
        .with_context(|| format!("read {}", key_file.display()))?;
    let mut fields = text.split_whitespace();
    let (Some(ty), Some(b64)) = (fields.next(), fields.next()) else {
        bail!("{} is not an OpenSSH public key line", key_file.display());
    };
    if ty.contains(['"', ',']) || b64.contains(['"', ',']) {
        bail!("{} is not an OpenSSH public key line", key_file.display());
    }
    if load_revoked(dir)?.iter().any(|r| r == fingerprint) {
        bail!("fingerprint {fingerprint} is revoked and cannot be enrolled again");
    }
    let path = dir.join("trusted-keys");
    let mut content = read_store(&path)?.unwrap_or_default();
    for line in content.lines() {
        if line.split_whitespace().next() == Some(fingerprint) {
            if line.contains(&format!("namespaces=\"{ns}\"")) {
                println!("already enrolled: {fingerprint} ({kind})");
                return Ok(());
            }
            bail!("fingerprint {fingerprint} is already enrolled as another kind");
        }
    }
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&format!("{fingerprint} namespaces=\"{ns}\" {ty} {b64}\n"));
    write_atomic(&path, &content)?;
    println!("enrolled: {fingerprint} ({kind})");
    Ok(())
}

fn revoke(dir: &Path, fingerprint: &str) -> Result<()> {
    if !valid_fingerprint(fingerprint) {
        bail!("--fingerprint is not a SHA256:<base64> fingerprint");
    }
    let mut revoked = load_revoked(dir)?;
    // Tombstone first: a crash between the two writes leaves the key revoked.
    if !revoked.iter().any(|r| r == fingerprint) {
        revoked.push(fingerprint.to_owned());
        let body: String = revoked.iter().map(|r| format!("{r}\n")).collect();
        write_atomic(&dir.join("revoked-keys"), &body)?;
    }
    let path = dir.join("trusted-keys");
    if let Some(content) = read_store(&path)? {
        let kept: String = content
            .lines()
            .filter(|l| l.split_whitespace().next() != Some(fingerprint))
            .map(|l| format!("{l}\n"))
            .collect();
        if kept != content {
            write_atomic(&path, &kept)?;
        }
    }
    println!("revoked: {fingerprint}");
    Ok(())
}

fn list(dir: &Path) -> Result<()> {
    // Read-only, but what it prints is the trust set: refuse an unsafe store.
    harness_core::remote_sig::trust_store_check(dir)?;
    let revoked = load_revoked(dir)?;
    let Some(content) = read_store(&dir.join("trusted-keys"))? else {
        return Ok(());
    };
    for line in content.lines().filter(|l| !l.trim().is_empty()) {
        let fp = line.split_whitespace().next().unwrap_or_default();
        if revoked.iter().any(|r| r == fp) {
            continue;
        }
        let kind = if line.contains(&format!("namespaces=\"{ANSWER_NS}\"")) {
            "answer"
        } else if line.contains(&format!("namespaces=\"{MACHINE_NS}\"")) {
            "machine"
        } else {
            "unknown"
        };
        println!("{fp} {kind}");
    }
    Ok(())
}
