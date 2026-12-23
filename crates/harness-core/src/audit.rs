//! Per-scope append-only, hash-chained audit log of every gate verdict
//! (want a14a2095, DESIGN-client-delivery B6).
//!
//! One file per [`Scope`]: [`audit_path`] = `scoped_dir(root, scope)/audit.jsonl`.
//! The root is `HARNESS_AUDIT_DIR` ([`AUDIT_DIR_ENV`]) or [`default_dir`]
//! (`~/.harness/audit`). One JSON object per line, keys in exactly this order:
//!
//! ```text
//! {"seq":N,"prev":"<64 hex>","hash":"<64 hex>","ts":"<rfc3339 ms Z>",
//!  "tool":..,"gate":..,"outcome":..,"rule":<string|null>,"session":..}
//! ```
//!
//! # Canonical form (what the hashes cover)
//!
//! * `seq`: 0-based, dense.
//! * `prev`: lowercase hex sha256 of the previous line's exact bytes without
//!   its trailing `\n`; 64 zeros for the first line.
//! * `hash`: lowercase hex sha256 of the compact `serde_json` serialization of
//!   the object `{"seq","prev","ts","tool","gate","outcome","rule","session"}`
//!   (that key order, i.e. the line with the `hash` member removed).
//! * A line is canonical only if it is byte-identical to the compact
//!   serialization of its parsed fields in the order above ([`verify_bytes`]
//!   rejects any other spelling, so whitespace edits do not pass).
//! * `session` is [`crate::usage_log::session_hash`] of the raw session id,
//!   never the raw id; an empty id is written as the literal `"none"`.
//!
//! # Concurrency and failure
//!
//! Appends take an exclusive `flock` on the log file around
//! read-last-line + append (works across threads and processes), retrying for
//! [`LOCK_BUDGET`]. A lock that cannot be taken, a last line that cannot be
//! read / parsed, or a file that does not end in `\n` is an `Err` and NOTHING
//! is written: a seq is never guessed. Off unix there is no lock, so append
//! is refused (`Err`).
//!
//! # Known limit
//!
//! Deleting whole TRAILING lines leaves a shorter, still self-consistent
//! chain; only an external copy of the head hash (printed by
//! `overwatch audit verify`) can detect it.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scope::{scoped_dir, Scope};

/// Env var overriding the audit root.
pub const AUDIT_DIR_ENV: &str = "HARNESS_AUDIT_DIR";

/// File name inside the scoped dir.
pub const AUDIT_FILE: &str = "audit.jsonl";

/// `prev` of the first line.
pub const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// How long an append waits for the lock before giving up with `Err`.
pub const LOCK_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

/// Env var: the live file is rotated once it is LARGER than this many bytes.
pub const MAX_BYTES_ENV: &str = "HARNESS_AUDIT_MAX_BYTES";

/// Default rotation limit (64 MiB).
pub const DEFAULT_MAX_BYTES: u64 = 64 << 20;

/// Scope-local record of dropped appends (JSON Lines), next to the log.
pub const FAILURES_FILE: &str = "audit-failures";

/// `~/.harness/audit` (home resolved by [`crate::config::home`]).
pub fn default_dir() -> PathBuf {
    crate::config::home().join(".harness").join("audit")
}

/// `scoped_dir(root, scope)/audit.jsonl`.
pub fn audit_path(root: &Path, scope: &Scope) -> PathBuf {
    scoped_dir(root, scope).join(AUDIT_FILE)
}

/// What to log. `session` is the RAW session id (hashed on write).
#[derive(Debug, Clone, Copy)]
pub struct Record<'a> {
    pub tool: &'a str,
    pub gate: &'a str,
    pub outcome: &'a str,
    pub rule: Option<&'a str>,
    pub session: &'a str,
}

/// Why an append wrote nothing.
#[derive(Debug)]
pub enum AuditError {
    Io(std::io::Error),
    /// The lock was not acquired within [`LOCK_BUDGET`] (or is unsupported).
    Lock(String),
    /// The existing log's tail cannot be continued (unreadable / not a chain line).
    BadTail(String),
}

impl std::fmt::Display for AuditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuditError::Io(e) => write!(f, "audit log io error: {e}"),
            AuditError::Lock(m) => write!(f, "audit log lock: {m}"),
            AuditError::BadTail(m) => write!(f, "audit log tail unusable: {m}"),
        }
    }
}

impl std::error::Error for AuditError {}

impl From<std::io::Error> for AuditError {
    fn from(e: std::io::Error) -> Self {
        AuditError::Io(e)
    }
}

/// The hashed part of a line (no `hash`), in canonical key order.
#[derive(Serialize)]
struct Body<'a> {
    seq: u64,
    prev: &'a str,
    ts: &'a str,
    tool: &'a str,
    gate: &'a str,
    outcome: &'a str,
    rule: Option<&'a str>,
    session: &'a str,
}

/// A full line, in canonical key order.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    seq: u64,
    prev: String,
    hash: String,
    ts: String,
    tool: String,
    gate: String,
    outcome: String,
    rule: Option<String>,
    session: String,
}

fn sha_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn body_hash(b: &Body<'_>) -> Result<String, serde_json::Error> {
    Ok(sha_hex(serde_json::to_string(b)?.as_bytes()))
}

fn entry_body(e: &Entry) -> Body<'_> {
    Body {
        seq: e.seq,
        prev: &e.prev,
        ts: &e.ts,
        tool: &e.tool,
        gate: &e.gate,
        outcome: &e.outcome,
        rule: e.rule.as_deref(),
        session: &e.session,
    }
}

#[cfg(unix)]
fn lock_exclusive(f: &std::fs::File) -> Result<(), AuditError> {
    use std::os::unix::io::AsRawFd;
    let start = std::time::Instant::now();
    loop {
        // SAFETY: `flock` on a valid fd owned by `f`; no memory is touched.
        let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::WouldBlock {
            return Err(AuditError::Lock(e.to_string()));
        }
        if start.elapsed() >= LOCK_BUDGET {
            return Err(AuditError::Lock(format!(
                "not acquired within {LOCK_BUDGET:?}"
            )));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[cfg(not(unix))]
fn lock_exclusive(_f: &std::fs::File) -> Result<(), AuditError> {
    Err(AuditError::Lock("no file lock on this platform".into()))
}

/// The last line (without `\n`) of `f`, `None` for an empty file.
fn read_last_line(f: &mut std::fs::File) -> Result<Option<Vec<u8>>, AuditError> {
    let len = f.metadata()?.len();
    if len == 0 {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(len - 1))?;
    let mut last = [0u8; 1];
    f.read_exact(&mut last)?;
    if last[0] != b'\n' {
        return Err(AuditError::BadTail(
            "file does not end with a newline".into(),
        ));
    }
    // Scan backwards in chunks for the newline that precedes the last line.
    let end = len - 1; // exclusive end of the last line's bytes
    let mut start = end;
    let mut tail: Vec<u8> = Vec::new();
    while start > 0 {
        let chunk = 4096.min(start);
        let from = start - chunk;
        f.seek(SeekFrom::Start(from))?;
        let mut buf = vec![0u8; chunk as usize];
        f.read_exact(&mut buf)?;
        if let Some(pos) = buf.iter().rposition(|b| *b == b'\n') {
            let mut piece = buf[pos + 1..].to_vec();
            piece.extend_from_slice(&tail);
            tail = piece;
            return Ok(Some(tail));
        }
        buf.extend_from_slice(&tail);
        tail = buf;
        start = from;
    }
    Ok(Some(tail))
}

/// `(seq, prev)` of the line that follows `last` (a line without its `\n`).
fn next_after(last: &[u8]) -> Result<(u64, String), AuditError> {
    let text = std::str::from_utf8(last)
        .map_err(|e| AuditError::BadTail(format!("last line is not UTF-8: {e}")))?;
    let e: Entry = serde_json::from_str(text)
        .map_err(|e| AuditError::BadTail(format!("last line does not parse: {e}")))?;
    let seq = e
        .seq
        .checked_add(1)
        .ok_or_else(|| AuditError::BadTail("seq overflow".into()))?;
    Ok((seq, sha_hex(last)))
}

#[cfg(unix)]
fn is_same_file(f: &std::fs::File, path: &Path) -> Result<bool, AuditError> {
    use std::os::unix::fs::MetadataExt;
    let a = f.metadata()?;
    match std::fs::metadata(path) {
        Ok(b) => Ok(a.dev() == b.dev() && a.ino() == b.ino()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(unix))]
fn is_same_file(_f: &std::fs::File, _path: &Path) -> Result<bool, AuditError> {
    Ok(true)
}

/// Size limit of the live file: [`MAX_BYTES_ENV`] if it parses to a positive
/// integer, else [`DEFAULT_MAX_BYTES`] (a bad value neither disables the log
/// nor rotates on every append).
fn max_bytes() -> u64 {
    std::env::var(MAX_BYTES_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_MAX_BYTES)
}

/// Rotated segments `audit.<n>.jsonl` in `dir`, sorted by numeric `n`.
pub fn segments(dir: &Path) -> std::io::Result<Vec<(u64, PathBuf)>> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(mid) = name
            .strip_prefix("audit.")
            .and_then(|s| s.strip_suffix(".jsonl"))
        {
            if let Ok(n) = mid.parse::<u64>() {
                if n > 0 {
                    v.push((n, e.path()));
                }
            }
        }
    }
    v.sort();
    Ok(v)
}

/// Append one line for `rec` to the chain of `scope` under `root`.
pub fn append_in(
    root: &Path,
    scope: &Scope,
    rec: &Record<'_>,
    now: DateTime<Utc>,
) -> Result<(), AuditError> {
    let path = audit_path(root, scope);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let max = max_bytes();
    let mut rotations = 0u32;
    let (mut f, last_line) = loop {
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(&path)?;
        lock_exclusive(&f)?;
        // A rotator may have renamed this inode away while we waited for the
        // lock: appending to it would write into a rotated segment.
        if !is_same_file(&f, &path)? {
            continue;
        }
        let len = f.metadata()?.len();
        if len > max {
            rotations += 1;
            if rotations > 8 {
                return Err(AuditError::Lock("rotation did not settle".into()));
            }
            // Rename under the lock. A failure is `Err` (nothing written): a
            // genesis `prev` is never invented to paper over it.
            let n = segments(&dir)?
                .last()
                .map_or(1, |(n, _)| n.saturating_add(1));
            std::fs::rename(&path, dir.join(format!("audit.{n}.jsonl")))?;
            continue; // reopen: a fresh live file, continued from the segment
        }
        let last_line = read_last_line(&mut f)?;
        break (f, last_line);
    };

    let (seq, prev) = match last_line {
        Some(bytes) => next_after(&bytes)?,
        None => match segments(&dir)?.last() {
            // Empty/absent live file after a rotation (or a crash between the
            // rename and the first append): continue from the newest segment.
            Some((_, seg)) => {
                let mut sf = std::fs::File::open(seg)?;
                match read_last_line(&mut sf)? {
                    Some(bytes) => next_after(&bytes)?,
                    None => return Err(AuditError::BadTail("newest segment is empty".into())),
                }
            }
            None => (0u64, GENESIS_PREV.to_string()),
        },
    };

    let ts = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let session = if rec.session.is_empty() {
        "none".to_string()
    } else {
        crate::usage_log::session_hash(rec.session)
    };
    let body = Body {
        seq,
        prev: &prev,
        ts: &ts,
        tool: rec.tool,
        gate: rec.gate,
        outcome: rec.outcome,
        rule: rec.rule,
        session: &session,
    };
    let hash = body_hash(&body).map_err(|e| AuditError::BadTail(e.to_string()))?;
    let entry = Entry {
        seq,
        prev: prev.clone(),
        hash,
        ts: ts.clone(),
        tool: rec.tool.to_string(),
        gate: rec.gate.to_string(),
        outcome: rec.outcome.to_string(),
        rule: rec.rule.map(str::to_string),
        session: session.clone(),
    };
    let mut line = serde_json::to_string(&entry).map_err(|e| AuditError::BadTail(e.to_string()))?;
    line.push('\n');
    // One write() under the lock; the lock drops with `f`.
    f.write_all(line.as_bytes())?;
    Ok(())
}

/// Result of checking a log. Three-valued: "cannot tell" is never `Intact`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verification {
    /// Every line is canonical and linked. `head` = last line's `hash`.
    Intact {
        entries: u64,
        head: String,
    },
    /// `first_bad_seq` is the 0-based POSITION of the first bad line.
    Broken {
        first_bad_seq: u64,
        reason: String,
    },
    Undetermined(String),
}

/// Verify the full bytes of an audit log.
pub fn verify_bytes(bytes: &[u8]) -> Verification {
    verify_chain(bytes, &[])
}

/// Read `dir`'s rotated segments (numeric order) then the live file as ONE
/// chain. `Ok((concatenated bytes, verdict))` when the files were readable;
/// `Err` is "cannot tell" (nothing to verify, or a file that cannot be read).
pub fn load_dir(dir: &Path) -> Result<(Vec<u8>, Verification), String> {
    let mut files: Vec<PathBuf> = match segments(dir) {
        Ok(v) => v.into_iter().map(|(_, p)| p).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("cannot list {}: {e}", dir.display())),
    };
    let live = dir.join(AUDIT_FILE);
    if live.exists() || files.is_empty() {
        files.push(live);
    }
    let mut all = Vec::new();
    let mut starts = Vec::new();
    let mut lines = 0u64;
    for (i, p) in files.iter().enumerate() {
        let b = match std::fs::read(p) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("no audit log at {}", p.display()));
            }
            Err(e) => return Err(format!("cannot read audit log {}: {e}", p.display())),
        };
        if i + 1 < files.len() {
            if b.is_empty() {
                return Err(format!("rotated segment {} is empty", p.display()));
            }
            if b.last() != Some(&b'\n') {
                return Ok((
                    all,
                    Verification::Broken {
                        first_bad_seq: lines + b.iter().filter(|c| **c == b'\n').count() as u64,
                        reason: format!("segment {} has no trailing newline", p.display()),
                    },
                ));
            }
        }
        starts.push(lines);
        lines += b.iter().filter(|c| **c == b'\n').count() as u64;
        all.extend_from_slice(&b);
    }
    let v = verify_chain(&all, &starts);
    Ok((all, v))
}

/// [`verify_bytes`] over concatenated segments; `starts` = the line positions
/// at which a segment begins (empty for a single file).
fn verify_chain(bytes: &[u8], starts: &[u64]) -> Verification {
    if bytes.is_empty() {
        return Verification::Undetermined("no audit log: file is empty".into());
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Verification::Undetermined("audit log is not valid UTF-8".into());
    };
    let terminated = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = body.split('\n').collect();
    let n = lines.len();
    let mut prev = GENESIS_PREV.to_string();
    let mut head = String::new();
    for (i, line) in lines.iter().enumerate() {
        let pos = i as u64;
        let is_last = i + 1 == n;
        let broken = |reason: String| Verification::Broken {
            first_bad_seq: pos,
            reason,
        };
        let value: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) if is_last && !terminated => {
                return broken(format!("truncated final line: {e}"));
            }
            Err(e) => {
                return Verification::Undetermined(format!(
                    "line at position {pos} is not valid JSON: {e}"
                ));
            }
        };
        let Ok(entry) = serde_json::from_value::<Entry>(value) else {
            return broken("line is not an audit entry".into());
        };
        if entry.seq != pos {
            if starts.contains(&pos) && entry.seq > pos {
                // First line after a gap between segments: it is the first
                // line whose `prev` does not follow, named by its own seq.
                return Verification::Broken {
                    first_bad_seq: entry.seq,
                    reason: format!("segment gap: expected seq {pos}, found {}", entry.seq),
                };
            }
            return broken(format!("seq {} at position {pos}", entry.seq));
        }
        if entry.prev != prev {
            return broken("prev does not match the previous line".into());
        }
        match body_hash(&entry_body(&entry)) {
            Ok(h) if h == entry.hash => {}
            Ok(_) => return broken("hash does not match the line content".into()),
            Err(e) => {
                return Verification::Undetermined(format!("cannot re-serialize line {pos}: {e}"));
            }
        }
        match serde_json::to_string(&entry) {
            Ok(canon) if canon == *line => {}
            Ok(_) => return broken("line is not in canonical form".into()),
            Err(e) => {
                return Verification::Undetermined(format!("cannot re-serialize line {pos}: {e}"));
            }
        }
        if is_last && !terminated {
            return broken("final line has no trailing newline".into());
        }
        prev = sha_hex(line.as_bytes());
        head = entry.hash;
    }
    Verification::Intact {
        entries: n as u64,
        head,
    }
}
