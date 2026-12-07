//! Observation reader (DESIGN-autonomous-harness S3-O1, first slice).
//!
//! Reads existing harness logs **read-only** and normalizes them into one
//! [`Observation`] shape, so later steps (mining, knowledge lookup) can ask
//! one question across sources. This slice reads two sources:
//!
//! * [`SourceId::UsageLog`] — the usage telemetry dir written by
//!   [`crate::usage_log`] (`*.jsonl` day files + `write-failures`).
//! * [`SourceId::BlastguardBlocks`] — blastguard's `blocks.jsonl`
//!   ([`crate::blocklog`]).
//!
//! # Cannot-determine is not "nothing there" (CLAUDE.md §3)
//!
//! Each source is read into a [`SourceReport`] whose `result` is a
//! [`Determination`]:
//!
//! * `Known(data)` — every file of the source was read and every non-empty
//!   line parsed; `data.observations` may be legitimately empty (read, zero
//!   records). It does NOT prove nothing was lost upstream: a usage record
//!   whose failure the writer could not even count
//!   ([`crate::usage_log::UsageError::CounterAlsoFailed`]) leaves no trace a
//!   reader can see.
//! * `Undetermined(reason)` — the source is missing or unreadable; has at
//!   least one non-empty line that is not a record of a known schema
//!   version (unparseable JSON, unknown `v` — usage: 1; blocks: 1 or 2 —, missing field, `ts` <= 0, a
//!   usage `session` that is not a 64-hex hash — counted in `bad_lines` and
//!   in the reason); (usage log) has no day file at all (nothing was ever
//!   recorded there: unmeasured, not zero); or (usage log) has a non-zero
//!   `write-failures` count. A missing source is `Undetermined`, not empty:
//!   "no file" is not "no events".
//!
//! [`find`] answers "is there any observation matching P" over several
//! reports: `Known(empty)` ("none found") only when **every** report is
//! `Known`; if any report is `Undetermined` and nothing matched in the known
//! ones, the answer is `Undetermined`. Matches found in known sources are
//! returned as `Known(matches)` even when another source is undetermined
//! (a positive finding stands; only "none" needs every source). So the
//! returned matches are an existence answer, NOT a complete count: when
//! another source was unreadable its matches are missing from the list. An
//! empty `reports` slice is `Undetermined` (no source was consulted).
//!
//! # What is copied
//!
//! Only timestamps, kinds, names / rule ids, usage subcommand names,
//! decisions / outcomes (and a block's `original_decision`) and a session
//! hash. Every blastguard block line becomes `kind = "block"` — the block
//! log records each call blastguard stopped or asked about, so `event`
//! (`deny` / `ask`) says which. A blastguard block's `command`, `tool_input`, `reason` and `cwd` are
//! NOT copied into an observation. The blocks' raw `session_id` is hashed
//! with [`crate::usage_log::session_hash`] so both sources join on the same
//! session key.
//!
//! # Read-only
//!
//! This module has no function that writes or creates any file.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::verdict::Determination;

/// Which log an observation came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceId {
    UsageLog,
    BlastguardBlocks,
}

/// One normalized observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub source: SourceId,
    pub ts: DateTime<Utc>,
    /// Usage log: the entry `kind` (`gate`, `hook`, …).
    /// Blastguard blocks: the constant `"block"`.
    pub kind: String,
    /// Usage log: `name`. Blastguard blocks: `rule_id` (`"<absent>"` if null).
    pub subject: String,
    /// Usage log: `sub` (subcommand name). Blastguard blocks: `None`.
    pub sub: Option<String>,
    /// Usage log: `outcome`. Blastguard blocks: `decision`.
    pub event: String,
    /// Blastguard blocks: `original_decision` (differs from `event` when an
    /// `ask` was hardened to `deny`). Usage log: `None`.
    pub original_event: Option<String>,
    /// One-way session hash ([`crate::usage_log::session_hash`]), if any.
    pub session: Option<String>,
}

/// The observations read from one source.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceData {
    pub observations: Vec<Observation>,
}

/// The result of reading one source.
#[derive(Debug)]
pub struct SourceReport {
    pub source: SourceId,
    /// The file or dir that was read.
    pub path: PathBuf,
    pub result: Determination<SourceData>,
    /// Non-empty lines that could not be parsed into an observation.
    pub bad_lines: usize,
}

/// Parse the lines of one file with `parse`; returns the observations and
/// the number of non-empty lines `parse` rejected. Empty / whitespace-only
/// lines are skipped and not counted as bad.
fn parse_lines(
    text: &str,
    parse: impl Fn(&serde_json::Value) -> Option<Observation>,
) -> (Vec<Observation>, usize) {
    let mut out = Vec::new();
    let mut bad = 0usize;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .and_then(|v| parse(&v))
        {
            Some(o) => out.push(o),
            None => bad += 1,
        }
    }
    (out, bad)
}

fn report(
    source: SourceId,
    path: &Path,
    observations: Vec<Observation>,
    bad_lines: usize,
    extra_undetermined: Option<String>,
) -> SourceReport {
    let mut reasons = Vec::new();
    if bad_lines > 0 {
        reasons.push(format!("{bad_lines} unparseable line(s)"));
    }
    if let Some(r) = extra_undetermined {
        reasons.push(r);
    }
    let result = if reasons.is_empty() {
        Determination::known(SourceData { observations })
    } else {
        Determination::undetermined(format!("{}: {}", path.display(), reasons.join("; ")))
    };
    SourceReport {
        source,
        path: path.to_path_buf(),
        result,
        bad_lines,
    }
}

fn undetermined_report(source: SourceId, path: &Path, why: String) -> SourceReport {
    SourceReport {
        source,
        path: path.to_path_buf(),
        result: Determination::undetermined(format!("{}: {why}", path.display())),
        bad_lines: 0,
    }
}

/// A required field that is a string or null (`None`); any other type, or
/// an absent key, is a schema violation (`Err`).
fn opt_str(v: &serde_json::Value, key: &str) -> Result<Option<String>, ()> {
    match v.get(key) {
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(serde_json::Value::Null) => Ok(None),
        _ => Err(()),
    }
}

fn is_session_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn usage_observation(v: &serde_json::Value) -> Option<Observation> {
    if v.get("v")?.as_u64()? != u64::from(crate::usage_log::SCHEMA_VERSION) {
        return None;
    }
    let ts = DateTime::parse_from_rfc3339(v.get("ts")?.as_str()?)
        .ok()?
        .with_timezone(&Utc);
    if ts.timestamp() <= 0 {
        return None;
    }
    // Written by usage_log as a one-way hash; anything else (a raw id, an
    // empty string) is not a record of this schema.
    let session = match opt_str(v, "session").ok()? {
        Some(s) if is_session_hash(&s) => Some(s),
        Some(_) => return None,
        None => None,
    };
    Some(Observation {
        source: SourceId::UsageLog,
        ts,
        kind: v.get("kind")?.as_str()?.to_string(),
        subject: v.get("name")?.as_str()?.to_string(),
        sub: opt_str(v, "sub").ok()?,
        event: v.get("outcome")?.as_str()?.to_string(),
        original_event: None,
        session,
    })
}

fn block_observation(v: &serde_json::Value) -> Option<Observation> {
    // Known block-log schema versions: 1 (no `original_decision`) and the
    // current crate::blocklog::VERSION (2). Anything else is not a record
    // this reader understands.
    let ver = v.get("v")?.as_u64()?;
    if ver != 1 && ver != crate::blocklog::VERSION {
        return None;
    }
    let ts_secs = v.get("ts")?.as_i64()?;
    if ts_secs <= 0 {
        return None;
    }
    let ts = DateTime::<Utc>::from_timestamp(ts_secs, 0)?;
    let original_event = match v.get("original_decision") {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Null) | None => None,
        Some(_) => return None,
    };
    let subject = match v.get("rule_id") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Null) | None => "<absent>".to_string(),
        Some(_) => return None,
    };
    let session = match v.get("session_id") {
        Some(serde_json::Value::String(s)) if !s.is_empty() => {
            Some(crate::usage_log::session_hash(s))
        }
        Some(serde_json::Value::String(_)) | Some(serde_json::Value::Null) | None => None,
        Some(_) => return None,
    };
    Some(Observation {
        source: SourceId::BlastguardBlocks,
        ts,
        kind: "block".to_string(),
        subject,
        sub: None,
        event: v.get("decision")?.as_str()?.to_string(),
        original_event,
        session,
    })
}

/// Read the usage telemetry dir (`*.jsonl` day files; `write-failures`).
pub fn read_usage_log(dir: &Path) -> SourceReport {
    let src = SourceId::UsageLog;
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return undetermined_report(src, dir, format!("cannot list dir ({e})")),
    };
    let mut files = Vec::new();
    for entry in entries {
        match entry {
            Ok(e) => {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jsonl") {
                    files.push(p);
                }
            }
            Err(e) => return undetermined_report(src, dir, format!("cannot list dir ({e})")),
        }
    }
    files.sort();
    if files.is_empty() {
        return undetermined_report(
            src,
            dir,
            "no day file (*.jsonl): nothing was ever recorded here — unmeasured, not zero"
                .to_string(),
        );
    }
    let mut observations = Vec::new();
    let mut bad = 0usize;
    for f in &files {
        match std::fs::read_to_string(f) {
            Ok(text) => {
                let (obs, b) = parse_lines(&text, usage_observation);
                observations.extend(obs);
                bad += b;
            }
            Err(e) => {
                return undetermined_report(src, dir, format!("cannot read {} ({e})", f.display()))
            }
        }
    }
    let failures = match crate::usage_log::write_failures_in(dir) {
        Ok(0) => None,
        Ok(n) => Some(format!(
            "{n} recorded write failure(s): records are missing"
        )),
        Err(e) => Some(format!("write-failures counter unreadable ({e})")),
    };
    report(src, dir, observations, bad, failures)
}

/// Read blastguard's `blocks.jsonl` at `path`.
pub fn read_blastguard_blocks(path: &Path) -> SourceReport {
    let src = SourceId::BlastguardBlocks;
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let (obs, bad) = parse_lines(&text, block_observation);
            report(src, path, obs, bad, None)
        }
        Err(e) => undetermined_report(src, path, format!("cannot read ({e})")),
    }
}

/// Observations matching `pred` across `reports` (see the module doc for
/// when "none" is `Known` and when it is `Undetermined`).
pub fn find<P: Fn(&Observation) -> bool>(
    reports: &[SourceReport],
    pred: P,
) -> Determination<Vec<Observation>> {
    if reports.is_empty() {
        return Determination::undetermined("find: no source was consulted");
    }
    let mut matches = Vec::new();
    let mut undetermined = Vec::new();
    for r in reports {
        match &r.result {
            Determination::Known(data) => {
                matches.extend(data.observations.iter().filter(|o| pred(o)).cloned())
            }
            Determination::Undetermined(u) => {
                undetermined.push(format!("{:?}: {}", r.source, u.reason()))
            }
        }
    }
    if !matches.is_empty() || undetermined.is_empty() {
        Determination::known(matches)
    } else {
        Determination::undetermined(format!(
            "no match in the readable sources, and {} source(s) could not be read: {}",
            undetermined.len(),
            undetermined.join(" | ")
        ))
    }
}
