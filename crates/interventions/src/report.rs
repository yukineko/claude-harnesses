//! `interventions report`: counts by kind. Unreadable lines and write failures
//! make the result incomplete (exit 2) — an unknown count is never shown as 0.
use crate::store::{base_dir, KINDS};
use chrono::{Duration, NaiveDate, Utc};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub struct Opts {
    pub since_days: i64,
    pub project: Option<String>,
    pub json: bool,
}

#[derive(Default)]
struct Tally {
    counts: BTreeMap<String, i64>,
    rules: BTreeMap<String, i64>,
    total: i64,
    undetermined: i64,
    unreadable: i64,
    write_failures: i64,
}

fn file_date(name: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(name.get(..10)?, "%Y-%m-%d").ok()
}

fn scan_line(t: &mut Tally, line: &str, project: Option<&str>) {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        t.unreadable += 1;
        return;
    };
    let Some(kind) = v.get("kind").and_then(Value::as_str) else {
        t.unreadable += 1;
        return;
    };
    if !KINDS.contains(&kind) {
        t.unreadable += 1;
        return;
    }
    if let Some(p) = project {
        if v.get("project").and_then(Value::as_str) != Some(p) {
            return;
        }
    }
    *t.counts.entry(kind.to_string()).or_insert(0) += 1;
    t.total += 1;
    if let Some(r) = v.get("rule").and_then(Value::as_str) {
        *t.rules.entry(r.to_string()).or_insert(0) += 1;
    }
    if v.get("parse").and_then(Value::as_str) != Some("ok") {
        t.undetermined += 1;
    }
}

fn scan_logs(t: &mut Tally, base: &std::path::Path, cutoff: NaiveDate, project: Option<&str>) {
    let rd = match std::fs::read_dir(base.join("log")) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => {
            t.unreadable += 1;
            return;
        }
    };
    let mut files = Vec::new();
    for ent in rd {
        match ent {
            Ok(e) => files.push(e.path()),
            Err(_) => t.unreadable += 1,
        }
    }
    files.sort();
    for f in files {
        if f.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if file_date(name).is_some_and(|d| d < cutoff) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&f) else {
            t.unreadable += 1;
            continue;
        };
        for raw in bytes.split(|b| *b == b'\n') {
            let Ok(line) = std::str::from_utf8(raw) else {
                t.unreadable += 1;
                continue;
            };
            if !line.trim().is_empty() {
                scan_line(t, line, project);
            }
        }
    }
}

fn scan_failures(t: &mut Tally, base: &std::path::Path, cutoff: NaiveDate) {
    let bytes = match std::fs::read(base.join("write-failures")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => {
            t.unreadable += 1;
            return;
        }
    };
    for raw in bytes.split(|b| *b == b'\n') {
        let line = String::from_utf8_lossy(raw);
        if line.trim().is_empty() {
            continue;
        }
        // Lines start with a timestamp; when it does not parse, count the line.
        let old = file_date(line.trim_start()).is_some_and(|d| d < cutoff);
        if !old {
            t.write_failures += 1;
        }
    }
}

pub fn run(o: &Opts) -> i32 {
    let base = base_dir();
    let cutoff = Utc::now().date_naive() - Duration::days(o.since_days);
    let mut t = Tally::default();
    scan_logs(&mut t, &base, cutoff, o.project.as_deref());
    scan_failures(&mut t, &base, cutoff);
    let complete = t.unreadable == 0 && t.write_failures == 0;
    let count = |k: &str| t.counts.get(k).copied().unwrap_or(0);
    if o.json {
        let cmap: Map<String, Value> = KINDS
            .iter()
            .map(|k| (k.to_string(), json!(count(k))))
            .collect();
        let u_ratio = if t.total > 0 {
            json!(count("U") as f64 / t.total as f64)
        } else {
            Value::Null
        };
        let out = json!({"since_days": o.since_days, "counts": cmap, "total": t.total,
            "undetermined": t.undetermined, "unreadable_lines": t.unreadable,
            "write_failures": t.write_failures, "complete": complete,
            "u_ratio": u_ratio, "rules": t.rules});
        println!("{out}");
    } else {
        println!("interventions (last {} days)", o.since_days);
        for k in KINDS {
            println!("  {k}: {}", count(k));
        }
        let unk = if complete {
            ""
        } else {
            " (unknown: incomplete, the true count may be higher)"
        };
        println!("total: {}{unk}", t.total);
        println!("undetermined: {}", t.undetermined);
        println!("unreadable_lines: {}", t.unreadable);
        println!("write_failures: {}", t.write_failures);
    }
    if complete {
        0
    } else {
        2
    }
}
