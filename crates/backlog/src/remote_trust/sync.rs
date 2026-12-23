//! `backlog remote sync --transport-dir D` — publish open asks to, and fetch
//! signed answers from, a transport directory (docs/specs/remote-coordination.md
//! §4.5, §5, R4) or, with `--relay URL`, from the HTTP relay (R6, relay.rs).
//! Verification of fetched answers is the same in-process code for both.
//!
//! Layout (choices of the R4 tests, tests/remote_r4_sync.rs):
//! - publish: `D/outbox-published/<machine>/<ask-id>.json`
//!   `{ask_id, machine, question, options, question_fp}` for every `open` ask
//!   that carries options and a question_fp (answered asks are never sent).
//! - fetch: every `D/answers/<machine>/*.json` is an R1 answer file and goes
//!   through `ask apply-signed`'s verification IN-PROCESS (no second copy of
//!   the checks). `<machine>` is the first line of `~/.harness/remote/machine-id`.
//!
//! Local state under `~/.harness/remote/`:
//! - `outbox/<ask-id>.json`: a pending publish. Written before any transport
//!   access and removed only after the transport copy is in place, so a
//!   failed publish is retained and retried by the next sync.
//! - `quarantine/<name>.<hash8>.json`: bytes of an answer that was refused.
//! - `inbox/<name>`: a copy of an answer that was applied.
//!
//! Acknowledge (R9): an answer that was applied, was applied earlier from the
//! same bytes, or is superseded (validly signed, ask no longer open: reported
//! once as "superseded", not a failure) is acknowledged by deleting its answer
//! file and its outbox file from the transport (relay: signed DELETE, 404 =
//! done; dir: file removal). A failed delete fails the sync and is retried.
//! An applied answer is also
//! recorded as `inbox/<stem>.<hash8>.json` (same bytes: skipped next time;
//! replay would be a no-op through the R2 nonce store anyway). A refused answer
//! is retried on every sync (it may become valid, e.g. once a key is enrolled);
//! its first refusal is quarantined as `quarantine/<stem>.<hash8>.json` and
//! fails that sync, a repeat refusal of the same bytes is reported on stderr
//! but does not fail the sync again.
//!
//! Fail-closed (CLAUDE.md §3): a transport that cannot be reached or written is
//! "unreachable ... not published" with exit != 0 and the outbox retained; an
//! answers directory that cannot be read is "fetch failed" with exit != 0,
//! never "no answers". A refused answer makes the sync exit 1 (restrictive),
//! after every other file was still processed. A local record that cannot be
//! read is reported and also makes the sync exit 1.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

use super::remote_dir;
use crate::ask;

/// Where asks are published to and answers fetched from. Verification and
/// application of fetched answers is shared (`fetch`), whatever the transport.
pub(crate) enum Transport {
    Dir(PathBuf),
    Relay(super::relay::RelayCfg),
}

pub(crate) fn run(transport: &Transport, status_source: super::StatusSource<'_>) -> Result<()> {
    // `machine-id` lives in the root-owned store; all other state (outbox,
    // inbox, quarantine, machine-key, nonces) stays in the per-user dir.
    // When the id cannot be read, the cause is usually a missing or unsafe
    // store: surface `trust_store_check`'s refusal (the same `sudo` setup
    // instructions `remote list` prints). If the store looks fine, the
    // original machine-id error stands. Either way sync fails.
    let store = remote_dir()?;
    let machine = match machine_id(&store) {
        Ok(m) => m,
        Err(e) => {
            harness_core::remote_sig::trust_store_check(&store)?;
            return Err(e);
        }
    };
    let remote = harness_core::remote_sig::user_remote_dir()?;
    // A relay needs its machine key and a speakable URL before anything else.
    let relay = match transport {
        Transport::Relay(cfg) => Some(super::relay::Relay::new(cfg, &machine, &remote)?),
        Transport::Dir(_) => None,
    };
    let mut problems: Vec<String> = Vec::new();

    // 1. Local outbox: what must be published (written before touching the
    //    transport, so a failure leaves it retained).
    let outbox = remote.join("outbox");
    std::fs::create_dir_all(&outbox)
        .with_context(|| format!("outbox {} cannot be created", outbox.display()))?;
    let open = match collect_open_asks(&machine) {
        Ok((open, skipped)) => {
            problems.extend(skipped);
            open
        }
        Err(e) => bail!("ask store cannot be read, nothing synced: {e:#}"),
    };
    for (id, rec) in &open {
        write_atomic(&outbox.join(format!("{id}.json")), rec)?;
    }
    // Drop pending publishes of asks that are no longer open (answered
    // elsewhere in the meantime). Only after the ask store read succeeded.
    let open_ids: BTreeSet<&String> = open.iter().map(|(i, _)| i).collect();
    for p in json_files(&outbox)? {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if !open_ids.iter().any(|i| i.as_str() == stem) {
            if let Err(e) = std::fs::remove_file(&p) {
                eprintln!("stale outbox entry {stem} could not be removed: {e}");
                problems.push(format!("stale outbox entry {stem} stays: {e}"));
            }
        }
    }

    // 2. Publish.
    if let Transport::Dir(transport) = transport {
        if !transport.is_dir() {
            let pending: Vec<String> = open.iter().map(|(i, _)| i.clone()).collect();
            eprintln!(
            "unreachable: transport {} is not an existing directory; not published: {} (retained in the outbox)",
            transport.display(),
            pending.join(", ")
        );
            bail!("transport unreachable: nothing published, nothing fetched");
        }
    }
    for p in json_files(&outbox)? {
        let name = p.file_name().map(|n| n.to_owned()).unwrap_or_default();
        let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let res = std::fs::read(&p)
            .with_context(|| format!("read {}", p.display()))
            .and_then(|bytes| match (transport, &relay) {
                (Transport::Dir(t), _) => {
                    publish_one(&t.join("outbox-published").join(&machine), &name, &bytes)
                }
                (Transport::Relay(_), Some(r)) => r.publish(&name.to_string_lossy(), &bytes),
                (Transport::Relay(_), None) => bail!("relay transport was not initialised"),
            });
        match res {
            Ok(()) => {
                if let Err(e) = std::fs::remove_file(&p) {
                    problems.push(format!("published {id} but the outbox entry stays: {e}"));
                } else {
                    println!("published {id}");
                }
            }
            Err(e) => {
                eprintln!("unreachable: {e:#}; not published: {id} (retained in the outbox)");
                problems.push(format!("not published: {id}"));
            }
        }
    }

    // 3. Fetch.
    let answers = match (transport, &relay) {
        (Transport::Dir(t), _) => Ok(t.join("answers").join(&machine)),
        (Transport::Relay(_), Some(r)) => r.fetch_to_dir(&remote),
        (Transport::Relay(_), None) => Err(anyhow!("relay transport was not initialised")),
    };
    match answers.and_then(|a| fetch(&a, &remote)) {
        Ok(fetched) => {
            for f in &fetched.rejected {
                problems.push(format!("rejected {f}"));
            }
            // 3b. Acknowledge (R9): remove what is dealt with from the
            //     transport. Local state is already final; a failed delete
            //     fails the sync and is retried (the answer is seen again and
            //     is a no-op / superseded). Outbox first, answer last, so a
            //     partial failure leaves the answer to trigger the retry.
            for name in &fetched.ack {
                if let Err(e) = acknowledge(transport, relay.as_ref(), &machine, name) {
                    eprintln!("acknowledge of {name} failed: {e:#}");
                    problems.push(format!("acknowledge of {name} failed"));
                }
            }
        }
        Err(e) => {
            eprintln!("fetch failed: {e:#}");
            problems.push("fetch failed".to_owned());
        }
    }

    // 4. Status snapshot (R7, relay only; the dir transport has no status
    //    channel and publishes none). After answers were applied, so it shows
    //    the post-apply state. Display-only (D9): a failure is reported and
    //    makes the sync exit nonzero, but never undoes or blocks step 3.
    if let Some(r) = &relay {
        let sent = build_snapshot(&machine, status_source)
            .and_then(|s| r.put_status(&serde_json::to_vec(&s)?));
        if let Err(e) = sent {
            eprintln!("status snapshot not published: {e:#}");
            problems.push("status snapshot not published".to_owned());
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        bail!("sync incomplete: {}", problems.join("; "))
    }
}

/// The R7 snapshot. Anything that cannot be read is an `Err` (no snapshot is
/// sent) or an explicit `unknown`, never a zero/empty count.
fn build_snapshot(
    machine: &str,
    status_source: super::StatusSource<'_>,
) -> Result<serde_json::Value> {
    let (tasks, tasks_path) = status_source().context("queue cannot be read")?;
    let titles = |status: &str| -> Vec<&str> {
        tasks
            .iter()
            .filter(|t| t.status == status)
            .map(|t| t.title.as_str())
            .collect()
    };
    let (pending, claimed) = (titles("pending"), titles("claimed"));
    let (open, _skipped) = collect_open_asks(machine).context("ask store cannot be read")?;
    let wants = match crate::wants::status_counts(&tasks_path) {
        Some(c) => serde_json::json!({"state": "known", "counts": c}),
        None => serde_json::json!({"state": "unknown"}),
    };
    let synced_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("clock is before the epoch")?
        .as_secs();
    Ok(serde_json::json!({
        "machine": machine,
        "synced_at": synced_at,
        "tasks": {
            "pending_count": pending.len(),
            "pending_titles": pending,
            "in_progress_count": claimed.len(),
            "in_progress_titles": claimed,
        },
        "asks": {"open": open.len()},
        "wants": wants,
    }))
}

fn machine_id(remote: &Path) -> Result<String> {
    let text = std::fs::read_to_string(remote.join("machine-id"))
        .context("this machine's id (machine-id) cannot be read")?;
    let id = text
        .lines()
        .next()
        .ok_or_else(|| anyhow!("machine-id is empty"))?
        .trim()
        .to_owned();
    if id.is_empty() || id.contains(['/', '\\', '\0']) || id == "." || id == ".." {
        bail!("machine-id is empty or not a plain name");
    }
    Ok(id)
}

/// Every `*.json` regular file directly in `dir`, sorted. A missing directory
/// is an error (callers create or check it first).
fn json_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let rd = std::fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))?;
    for e in rd {
        let p = e.with_context(|| format!("read {}", dir.display()))?.path();
        let is_json = p.extension().is_some_and(|x| x == "json");
        if is_json && p.is_file() {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

/// The publishable form of every open ask with options + question_fp, plus a
/// list of unreadable records (reported, never silently dropped).
type OpenAsks = (Vec<(String, serde_json::Value)>, Vec<String>);

fn collect_open_asks(machine: &str) -> Result<OpenAsks> {
    let root = ask::machine_asks_dir()?;
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let rd = match std::fs::read_dir(&root) {
        Ok(rd) => rd,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((out, skipped)),
        Err(e) => return Err(e).with_context(|| format!("read {}", root.display())),
    };
    for slug in rd {
        let slug = slug?.path();
        if !slug.is_dir() {
            continue;
        }
        for p in json_files(&slug)? {
            let id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_owned();
            let rec: serde_json::Value = match std::fs::read(&p)
                .map_err(anyhow::Error::from)
                .and_then(|b| serde_json::from_slice(&b).map_err(anyhow::Error::from))
            {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("ask record {} cannot be read: {e:#}", p.display());
                    skipped.push(format!("unreadable ask record {id}"));
                    continue;
                }
            };
            if rec["status"] != "open" || rec["options"].is_null() || rec["question_fp"].is_null() {
                continue;
            }
            let Some(question) = rec["question"].as_str() else {
                skipped.push(format!("ask record {id} has no question"));
                continue;
            };
            out.push((
                id.clone(),
                serde_json::json!({
                    "ask_id": id,
                    "machine": machine,
                    "question": question,
                    "options": rec["options"],
                    "question_fp": rec["question_fp"],
                }),
            ));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((out, skipped))
}

/// Atomic, idempotent write of `bytes` as `dir/name` (identical content is left
/// untouched).
fn publish_one(dir: &Path, name: &std::ffi::OsStr, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let dest = dir.join(name);
    if !std::fs::read(&dest).is_ok_and(|b| b == bytes) {
        write_bytes_atomic(&dest, bytes)?;
    }
    // The rename is only durable once the directory entry is flushed; until
    // then the outbox entry must stay, so a failure here keeps it.
    sync_dir(dir)
}

fn sync_dir(dir: &Path) -> Result<()> {
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .with_context(|| format!("fsync directory {}", dir.display()))
}

fn write_atomic(path: &Path, value: &serde_json::Value) -> Result<()> {
    write_bytes_atomic(path, &serde_json::to_vec_pretty(value)?)
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let res = (|| -> Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(bytes)
            .and_then(|()| f.sync_all())
            .with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("publish {}", path.display()))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Delete the ask's outbox file and its answer file from the transport. Both
/// are attempted; a file that is already gone is success.
fn acknowledge(
    transport: &Transport,
    relay: Option<&super::relay::Relay>,
    machine: &str,
    name: &str,
) -> Result<()> {
    let gone = |p: &Path| match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(anyhow!("remove {}: {e}", p.display())),
    };
    let (a, b) = match (transport, relay) {
        (Transport::Dir(t), _) => (
            gone(&t.join("outbox-published").join(machine).join(name)),
            gone(&t.join("answers").join(machine).join(name)),
        ),
        (Transport::Relay(_), Some(r)) => (r.delete("outbox", name), r.delete("answers", name)),
        (Transport::Relay(_), None) => bail!("relay transport was not initialised"),
    };
    a.and(b)
}

/// What `fetch` found: refused files (fail the sync) and the names of files
/// that are dealt with and may be acknowledged (R9): applied now, applied
/// earlier from the same bytes, or superseded (validly signed but the ask is
/// no longer open).
#[derive(Default)]
struct Fetched {
    rejected: Vec<String>,
    ack: Vec<String>,
}

/// Apply every answer file in `answers`. An unreadable directory is an `Err`
/// ("fetch failed"); a directory that does not exist yet means the relay holds
/// no answers for this machine.
fn fetch(answers: &Path, remote: &Path) -> Result<Fetched> {
    let files = match json_files(answers) {
        Ok(f) => f,
        Err(e) => {
            let missing = e
                .chain()
                .filter_map(|c| c.downcast_ref::<std::io::Error>())
                .any(|io| io.kind() == ErrorKind::NotFound);
            if missing && !answers.exists() {
                return Ok(Fetched::default());
            }
            return Err(e);
        }
    };
    let mut rejected = Vec::new();
    let mut ack = Vec::new();
    for f in files {
        let name = f
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow!("answer file name is not UTF-8: {}", f.display()))?
            .to_owned();
        let bytes = match std::fs::read(&f) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("fetch failed: {name}: {e}");
                rejected.push(format!("{name} (unreadable)"));
                continue;
            }
        };
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .take(4)
            .map(|b| format!("{b:02x}"))
            .collect();
        let stem = name.trim_end_matches(".json");
        let kept_name = format!("{stem}.{hash}.json");
        let inbox = remote.join("inbox").join(&kept_name);
        if inbox.is_file() {
            ack.push(name); // already applied from these exact bytes
            continue;
        }
        match ask::apply_signed_file(&f) {
            Ok(()) => {
                if let Err(e) = keep(&remote.join("inbox"), &kept_name, &bytes) {
                    eprintln!("applied {name} but the inbox copy failed: {e:#}");
                }
                ack.push(name);
            }
            Err(e)
                if e.chain().any(|c| {
                    c.downcast_ref::<ask::remote_answer::Refused>()
                        .is_some_and(|r| r.not_open)
                }) =>
            {
                // R9: validly signed, but the ask can take no answer any more
                // (an earlier one stands). Reported once, acked, not a failure.
                eprintln!("superseded {name} (ask {stem}): {e:#}; acknowledged");
                ack.push(name);
            }
            Err(e) => {
                eprintln!("rejected {name}: {e:#}");
                let quarantine = remote.join("quarantine");
                // Counted on every sync while the file is still in the
                // transport; the quarantine copy is written only once.
                if !quarantine.join(&kept_name).is_file() {
                    if let Err(qe) = keep(&quarantine, &kept_name, &bytes) {
                        eprintln!("quarantine of {name} failed: {qe:#}");
                    }
                }
                rejected.push(name);
            }
        }
    }
    Ok(Fetched { rejected, ack })
}

fn keep(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    write_bytes_atomic(&dir.join(name), bytes)
}
