//! `overwatch mine` — DESIGN-client-delivery C2 miner (want e5db3eb4).
//!
//! Attributes two kinds of review candidates **per (gate, rule)** from logs
//! that already exist:
//!
//! * **false-positive candidate**: a `block`/`deny`/`ask` verdict of
//!   (gate, rule) in session S followed by a LATER human override
//!   (`skip_consumed` in `gates/<gate>/log.jsonl`) for the same gate+session.
//! * **missed-detection candidate**: an `allow` verdict of (gate, rule) in
//!   session S followed by a LATER churn record (`churn.jsonl`, fix|revert).
//!
//! Inputs under `--logs DIR`: `usage/*.jsonl` (harness-core usage_log verdict
//! lines), `blocks/blocks.jsonl` (blocklog; validated, not joined),
//! `gates/<gate>/log.jsonl`, `churn.jsonl`.
//!
//! These are candidates for a human to look at, not verdicts about the gate.
//! Fail-closed: an unreadable file or a corrupt line is counted and its file
//! named (`undetermined_*`), never dropped; any of them makes the status
//! `undetermined` (exit 2) even when no candidate was found. Zero verdicts
//! read is `no_data` (exit 1), never a success-looking zero.
//!
//! Sessions: usage lines store a one-way session hash while gate-state logs
//! store the raw id, so overrides/churn match a verdict session either as-is
//! or via `usage_log::session_hash`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use harness_core::boundary;
use harness_core::usage_log::session_hash;
use harness_core::verdict::Determination;
use serde_json::{json, Value};

pub const EXIT_NO_DATA: i32 = 1;
pub const EXIT_UNDETERMINED: i32 = 2;

#[derive(Default)]
pub struct Report {
    pub undetermined_lines: u64,
    pub undetermined_sources: BTreeSet<String>,
    pub verdicts_seen: u64,
    /// Verdicts with no session id: cannot be joined, so cannot be a candidate.
    pub unattributed_verdicts: u64,
    /// Overrides without a `ts`: order unknowable, counted as later.
    pub unordered_overrides: u64,
    pub false_positive: BTreeMap<(String, String), u64>,
    pub missed_detection: BTreeMap<(String, String), u64>,
}

impl Report {
    fn bad(&mut self, path: &Path) {
        self.undetermined_lines += 1;
        self.undetermined_sources.insert(path.display().to_string());
    }

    /// Record an undetermined path and yield nothing to iterate.
    fn take<T>(&mut self, r: Result<T, PathBuf>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(p) => {
                self.bad(&p);
                None
            }
        }
    }

    pub fn state(&self) -> &'static str {
        if self.undetermined_lines > 0 {
            "undetermined"
        } else if self.verdicts_seen == 0 {
            "no_data"
        } else {
            "ok"
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self.state() {
            "ok" => 0,
            "undetermined" => EXIT_UNDETERMINED,
            _ => EXIT_NO_DATA,
        }
    }

    pub fn to_json(&self) -> Value {
        let rows = |m: &BTreeMap<(String, String), u64>| -> Vec<Value> {
            m.iter()
                .map(|((g, r), c)| json!({"gate": g, "rule_id": r, "count": c}))
                .collect()
        };
        json!({
            "status": self.state(),
            "undetermined_lines": self.undetermined_lines,
            "undetermined_sources": self.undetermined_sources.iter().collect::<Vec<_>>(),
            "verdicts_seen": self.verdicts_seen,
            "unattributed_verdicts": self.unattributed_verdicts,
            "unordered_overrides": self.unordered_overrides,
            "false_positive_candidates": rows(&self.false_positive),
            "missed_detection_candidates": rows(&self.missed_detection),
        })
    }
}

/// Every JSON-object line of `path`. A non-object line is recorded
/// undetermined; a missing file is absent, not an error. `Err(path)` = the
/// file could not be determined; hand it to [`Report::take`].
fn read_objects(
    path: &Path,
    rep: &mut Report,
) -> Result<Vec<serde_json::Map<String, Value>>, PathBuf> {
    let text = match boundary::read_to_string(path) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => String::new(),
        Determination::Undetermined(_) => return Err(path.to_path_buf()),
    };
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(line) {
            Ok(Value::Object(o)) => out.push(o),
            _ => rep.bad(path),
        }
    }
    Ok(out)
}

/// Sorted entries of `dir`; NotFound -> empty, other failure -> `Err(dir)`.
fn list_dir(dir: &Path) -> Result<Vec<PathBuf>, PathBuf> {
    match boundary::read_dir_entries(dir) {
        Determination::Known(mut v) => {
            v.sort();
            Ok(v)
        }
        Determination::Undetermined(_) => Err(dir.to_path_buf()),
    }
}

fn ts_ms(o: &serde_json::Map<String, Value>) -> Option<i64> {
    let s = o.get("ts")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn str_of<'a>(o: &'a serde_json::Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Insert both the raw id and its usage hash so either form matches.
fn add_keyed(m: &mut HashMap<String, Vec<Option<i64>>>, session: &str, ts: Option<i64>) {
    m.entry(session.to_string()).or_default().push(ts);
    m.entry(session_hash(session)).or_default().push(ts);
}

fn later(times: Option<&Vec<Option<i64>>>, after: i64, rep: &mut Report) -> bool {
    let Some(ts) = times else { return false };
    let mut hit = false;
    for t in ts {
        match t {
            Some(t) if *t > after => hit = true,
            Some(_) => {}
            None => {
                rep.unordered_overrides += 1;
                hit = true;
            }
        }
    }
    hit
}

/// Pure core over a log directory.
pub fn mine_dir(dir: &Path) -> Report {
    let mut rep = Report::default();
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => {}
        _ => {
            rep.bad(dir);
            return rep;
        }
    }

    // blocks.jsonl: validated for corruption only.
    let r = read_objects(&dir.join("blocks").join("blocks.jsonl"), &mut rep);
    rep.take(r);

    // gate overrides: (gate, session-key) -> times
    let mut overrides: HashMap<(String, String), Vec<Option<i64>>> = HashMap::new();
    for g in {
        let r = list_dir(&dir.join("gates"));
        rep.take(r)
    }
    .into_iter()
    .flatten()
    {
        let Some(gate) = g.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            rep.bad(&g);
            continue;
        };
        let log = g.join("log.jsonl");
        for o in {
            let r = read_objects(&log, &mut rep);
            rep.take(r)
        }
        .into_iter()
        .flatten()
        {
            if str_of(&o, "event") != Some("skip_consumed") {
                continue;
            }
            let Some(s) = str_of(&o, "session").or_else(|| str_of(&o, "session_id")) else {
                rep.bad(&log);
                continue;
            };
            let ts = if o.contains_key("ts") {
                match ts_ms(&o) {
                    Some(t) => Some(t),
                    None => {
                        rep.bad(&log);
                        continue;
                    }
                }
            } else {
                None
            };
            let mut one = HashMap::new();
            add_keyed(&mut one, s, ts);
            for (k, v) in one {
                overrides.entry((gate.clone(), k)).or_default().extend(v);
            }
        }
    }

    // churn
    let churn_path = dir.join("churn.jsonl");
    let mut churn: HashMap<String, Vec<Option<i64>>> = HashMap::new();
    for o in {
        let r = read_objects(&churn_path, &mut rep);
        rep.take(r)
    }
    .into_iter()
    .flatten()
    {
        let kind_ok = matches!(str_of(&o, "kind"), Some("fix" | "revert"));
        match (str_of(&o, "session"), ts_ms(&o)) {
            (Some(s), Some(t)) if kind_ok => add_keyed(&mut churn, s, Some(t)),
            _ => rep.bad(&churn_path),
        }
    }

    // verdicts
    let usage = dir.join("usage");
    for f in {
        let r = list_dir(&usage);
        rep.take(r)
    }
    .into_iter()
    .flatten()
    {
        if f.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        for o in {
            let r = read_objects(&f, &mut rep);
            rep.take(r)
        }
        .into_iter()
        .flatten()
        {
            match str_of(&o, "kind") {
                Some("gate") => {}
                Some(_) => continue,
                None => {
                    rep.bad(&f);
                    continue;
                }
            }
            let (Some(gate), Some(outcome), Some(ts)) =
                (str_of(&o, "name"), str_of(&o, "outcome"), ts_ms(&o))
            else {
                rep.bad(&f);
                continue;
            };
            rep.verdicts_seen += 1;
            let rule = str_of(&o, "rule").unwrap_or("(no-rule)").to_string();
            let Some(session) = str_of(&o, "session") else {
                rep.unattributed_verdicts += 1;
                continue;
            };
            let key = (gate.to_string(), rule);
            match outcome {
                "block" | "deny" | "ask" => {
                    let times = overrides.get(&(gate.to_string(), session.to_string()));
                    if later(times, ts, &mut rep) {
                        *rep.false_positive.entry(key).or_insert(0) += 1;
                    }
                }
                "allow" => {
                    if later(churn.get(session), ts, &mut rep) {
                        *rep.missed_detection.entry(key).or_insert(0) += 1;
                    }
                }
                _ => rep.bad(&f),
            }
        }
    }
    rep
}

/// CLI entry. Returns the process exit code.
pub fn run_cli(logs: Option<&Path>, json_out: bool) -> i32 {
    let Some(dir) = logs else {
        eprintln!(
            "overwatch mine: --logs DIR is required (the usage, blocks, gate-state and churn logs live under different roots, so there is no single default); undetermined"
        );
        return EXIT_UNDETERMINED;
    };
    let rep = mine_dir(dir);
    if json_out {
        println!("{}", rep.to_json());
    } else {
        println!(
            "status {}: {} verdicts, {} undetermined line(s)",
            rep.state(),
            rep.verdicts_seen,
            rep.undetermined_lines
        );
        for (title, m) in [
            ("false-positive candidates", &rep.false_positive),
            ("missed-detection candidates", &rep.missed_detection),
        ] {
            println!("{title}:");
            for ((g, r), c) in m {
                println!("  {g} {r} x{c}");
            }
        }
        for s in &rep.undetermined_sources {
            println!("undetermined source: {s}");
        }
    }
    rep.exit_code()
}
