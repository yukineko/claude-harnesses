//! Usage telemetry writer (DESIGN-autonomous-harness S1-U1).
//!
//! One JSONL line per event under `~/.harness/usage/YYYY-MM-DD.jsonl`
//! (the date is the **UTC** date of the event timestamp), append-only:
//!
//! ```json
//! {"v":1,"ts":"RFC3339","kind":"gate","name":"blastguard","sub":null,"outcome":"allow","session":"<hash>"}
//! ```
//!
//! **This module is named `usage_log`, not `usage`**: `crate::usage` is the
//! pre-existing per-model token aggregation from a transcript.
//!
//! # What is never written
//!
//! The event type carries only a kind, a plugin/skill/CLI name, an optional
//! subcommand name, an outcome, and a session id. There is no field for a
//! command line, a prompt, or a `tool_input` body, and the session id is
//! written only as a one-way hash.
//!
//! # Failure is not success (CLAUDE.md §1/§3)
//!
//! The telemetry output feeds a later decision (prune / archival of unused
//! plugins), so a lost record must not read as "not used". A failed append is
//! therefore:
//!
//! 1. returned as `Err` (never swallowed), and
//! 2. counted by appending one line to `<dir>/write-failures` (append-only;
//!    the count is the number of lines, each carrying the UTC timestamp so a
//!    report can mark that day `unmeasured`).
//! 3. If the failure counter cannot be appended either, a diagnostic is
//!    written to the caller's diagnostic sink (stderr for [`record`]) and the
//!    error says so ([`UsageError::CounterAlsoFailed`]).
//!
//! The *caller* decides what a telemetry failure means for its own result;
//! for gates it must change nothing (S1-U2). This module never decides that.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;

/// Schema version written as `"v"`.
pub const SCHEMA_VERSION: u32 = 1;

/// Name of the append-only failure counter file inside the usage dir.
pub const WRITE_FAILURES_FILE: &str = "write-failures";

/// Which entry point produced the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Gate,
    Pretooluse,
    Hook,
    Cli,
    Skill,
    /// "The recording point was alive" marker. A day without one is
    /// `unmeasured`, not "zero uses" (S1-U4).
    Heartbeat,
}

/// What the entry point decided, when it decides anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Outcome {
    #[serde(rename = "allow")]
    Allow,
    #[serde(rename = "block")]
    Block,
    #[serde(rename = "panic")]
    Panic,
    /// The entry point holds no verdict (observability hook, CLI, skill).
    #[serde(rename = "n/a")]
    NotApplicable,
}

/// One usage event. Deliberately has no field that could carry a command,
/// prompt or tool input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub kind: Kind,
    /// Plugin / hook / CLI / skill name.
    pub name: String,
    /// Subcommand name, if any.
    pub sub: Option<String>,
    pub outcome: Outcome,
    /// Raw session id. Written only as a one-way hash ([`session_hash`]).
    pub session: Option<String>,
}

/// Why an event was not recorded.
#[derive(Debug)]
pub enum UsageError {
    /// The day file could not be appended; the failure counter WAS appended.
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The day file could not be appended AND the failure counter could not
    /// be appended either; a diagnostic was written to the diag sink.
    CounterAlsoFailed {
        path: PathBuf,
        source: std::io::Error,
        counter_path: PathBuf,
        counter_source: std::io::Error,
    },
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageError::Write { path, source } => {
                write!(f, "usage_log: could not append to {} ({source})", path.display())
            }
            UsageError::CounterAlsoFailed {
                path,
                source,
                counter_path,
                counter_source,
            } => write!(
                f,
                "usage_log: could not append to {} ({source}) and could not count the failure in {} ({counter_source})",
                path.display(),
                counter_path.display()
            ),
        }
    }
}

impl std::error::Error for UsageError {}

/// `~/.harness/usage` (home resolved by [`crate::config::home`]).
pub fn default_dir() -> PathBuf {
    crate::config::home().join(".harness").join("usage")
}

/// Path of the day file for `now` inside `dir`: `<dir>/YYYY-MM-DD.jsonl` (UTC date).
pub fn day_file(dir: &Path, now: DateTime<Utc>) -> PathBuf {
    dir.join(format!("{}.jsonl", now.format("%Y-%m-%d")))
}

/// Domain separator so this hash is not interchangeable with any other
/// sha256-of-session-id in the harness.
const SESSION_HASH_DOMAIN: &[u8] = b"harness-usage-log/v1/session\0";

/// One-way hash of a session id (hex). Same input → same output; the raw id
/// is not recoverable from it.
pub fn session_hash(session: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(SESSION_HASH_DOMAIN);
    h.update(session.as_bytes());
    format!("{:x}", h.finalize())
}

/// The on-disk record. Built only from an [`Event`], so it cannot carry a
/// field the event does not have.
#[derive(Serialize)]
struct Line<'a> {
    v: u32,
    ts: String,
    kind: Kind,
    name: &'a str,
    sub: Option<&'a str>,
    outcome: Outcome,
    session: Option<String>,
}

/// Serialize `event` at `now` to the single JSON line that would be written
/// (no trailing newline). Exposed so the schema can be asserted directly.
///
/// [`record_in`] does not use the fallback below: there a serialization
/// failure is a write failure (counted, `Err`).
pub fn to_line(event: &Event, now: DateTime<Utc>) -> String {
    try_to_line(event, now).unwrap_or_else(|e| {
        serde_json::json!({ "v": SCHEMA_VERSION, "serialize_error": e.to_string() }).to_string()
    })
}

fn try_to_line(event: &Event, now: DateTime<Utc>) -> Result<String, serde_json::Error> {
    let line = Line {
        v: SCHEMA_VERSION,
        ts: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        kind: event.kind,
        name: &event.name,
        sub: event.sub.as_deref(),
        outcome: event.outcome,
        session: event.session.as_deref().map(session_hash),
    };
    serde_json::to_string(&line)
}

/// One line of the failure counter: when it failed and which file.
fn failure_line(path: &Path, now: DateTime<Utc>, err: &std::io::Error) -> String {
    serde_json::json!({
        "ts": now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "file": path.file_name().map(|n| n.to_string_lossy().into_owned()),
        "error": err.to_string(),
    })
    .to_string()
}

/// Record `event` into [`default_dir`] at the current time; diagnostics go to stderr.
#[must_use = "a telemetry write failure must be observed, not dropped"]
pub fn record(event: &Event) -> Result<(), UsageError> {
    let mut stderr = std::io::stderr();
    record_in(&default_dir(), event, Utc::now(), &mut stderr)
}

/// Record `event` into `dir` at `now`. When both the day file and the failure
/// counter cannot be appended, a one-line diagnostic is written to `diag`.
#[must_use = "a telemetry write failure must be observed, not dropped"]
pub fn record_in(
    dir: &Path,
    event: &Event,
    now: DateTime<Utc>,
    diag: &mut dyn std::io::Write,
) -> Result<(), UsageError> {
    let path = day_file(dir, now);
    let written = try_to_line(event, now)
        .map_err(std::io::Error::other)
        .and_then(|line| crate::append::append_line(&path, &line));
    let source = match written {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };

    let counter_path = dir.join(WRITE_FAILURES_FILE);
    match crate::append::append_line(&counter_path, &failure_line(&path, now, &source)) {
        Ok(()) => Err(UsageError::Write { path, source }),
        Err(counter_source) => {
            let err = UsageError::CounterAlsoFailed {
                path,
                source,
                counter_path,
                counter_source,
            };
            // Last resort: the diag sink. If even that fails there is no
            // channel left; the `Err` below still reaches the caller.
            let _ = writeln!(
                diag,
                "warning: {err} — this usage record is LOST and the loss is NOT counted"
            );
            Err(err)
        }
    }
}

/// Number of recorded write failures in `dir` (lines of [`WRITE_FAILURES_FILE`]).
/// A missing counter file is `Ok(0)`; an unreadable one is `Err`.
pub fn write_failures_in(dir: &Path) -> std::io::Result<u64> {
    match std::fs::read(dir.join(WRITE_FAILURES_FILE)) {
        Ok(bytes) => Ok(bytes
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .count() as u64),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}
