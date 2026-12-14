//! Storage: append-only `log/YYYY-MM-DD.jsonl` plus a `write-failures` sidecar.
//! A failed write is never dropped silently: it goes to `write-failures` (which
//! `report` counts as "incomplete"), and if even that fails, to stderr.
use chrono::Utc;
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

pub const KINDS: [&str; 10] = ["H1", "H2", "H3", "H4", "H5", "H6", "H7", "O", "D", "U"];

/// `INTERVENTIONS_DIR` if set (non-empty), else `<home>/.interventions`.
pub fn base_dir() -> PathBuf {
    match std::env::var_os("INTERVENTIONS_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => harness_core::config::base_dir("interventions"),
    }
}

/// Project key for `cwd`: the key of the MAIN worktree root, so it is one value
/// per repo from every linked worktree. Not determinable -> `"unknown"`.
pub fn project_of(cwd: &std::path::Path) -> String {
    use harness_core::projkey::{main_worktree_root, project_key};
    use harness_core::verdict::Determination;
    match main_worktree_root(cwd) {
        Determination::Known(root) => project_key(&root),
        _ => "unknown".to_string(),
    }
}

pub fn now_ts() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn today() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

/// Truncate to at most `max` bytes on a char boundary.
pub fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or("")
}

pub fn record(
    kind: &str,
    source: &str,
    project: &str,
    session: &str,
    parse: &str,
    detail: Value,
) -> Value {
    json!({"v":1,"ts":now_ts(),"kind":kind,"source":source,"project":project,
           "session":session,"parse":parse,"detail":detail})
}

/// Append one record to today's log. Returns the error text on failure.
pub fn append(rec: &Value) -> Result<(), String> {
    let log = base_dir().join("log");
    std::fs::create_dir_all(&log).map_err(|e| format!("create {}: {e}", log.display()))?;
    let path = log.join(format!("{}.jsonl", today()));
    let mut line = rec.to_string();
    line.push('\n');
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    f.write_all(line.as_bytes())
        .map_err(|e| format!("write {}: {e}", path.display()))
}

fn append_failure_line(line: &str) -> Result<(), String> {
    let dir = base_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("write-failures"))
        .map_err(|e| e.to_string())?;
    f.write_all(line.as_bytes()).map_err(|e| e.to_string())
}

/// Note a failed write: sidecar file first, stderr if that fails too.
pub fn note_failure(msg: &str) {
    let flat = msg.replace(['\n', '\r'], " ");
    let line = format!("{} {flat}\n", now_ts());
    if let Err(e) = append_failure_line(&line) {
        eprintln!("interventions: write FAILED ({flat}) and could not be noted ({e})");
    }
}

/// The most recent record of `session` (looking at the newest two log files).
/// `Ok(None)` = none found; `Err` = could not be read, so the caller must not
/// attribute anything (an unreadable line may have been that record).
pub fn last_record_in_session(session: &str) -> Result<Option<Value>, String> {
    let log = base_dir().join("log");
    let rd = match std::fs::read_dir(&log) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read_dir {}: {e}", log.display())),
    };
    let mut files = Vec::new();
    for ent in rd {
        let p = ent.map_err(|e| format!("read_dir entry: {e}"))?.path();
        if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            files.push(p);
        }
    }
    files.sort();
    for f in files.iter().rev().take(2) {
        let bytes = std::fs::read(f).map_err(|e| format!("read {}: {e}", f.display()))?;
        for raw in bytes.split(|b| *b == b'\n').rev() {
            let line = std::str::from_utf8(raw).map_err(|e| format!("utf8: {e}"))?;
            if line.trim().is_empty() {
                continue;
            }
            let v: Value = serde_json::from_str(line).map_err(|e| format!("parse: {e}"))?;
            if v.get("session").and_then(Value::as_str) == Some(session) {
                return Ok(Some(v));
            }
        }
    }
    Ok(None)
}
