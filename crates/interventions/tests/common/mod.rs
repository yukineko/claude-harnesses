//! Shared helpers for the interventions integration tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

pub fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_interventions"))
}

/// Run the binary with `INTERVENTIONS_DIR=dir`, optional stdin.
pub fn run(dir: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut cmd = bin();
    cmd.args(args)
        .env("INTERVENTIONS_DIR", dir)
        .env_remove("HARNESS_SANDBOX_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn interventions");
    let mut si = child.stdin.take().expect("stdin");
    if let Some(s) = stdin {
        let _ = si.write_all(s.as_bytes());
    }
    drop(si);
    child.wait_with_output().expect("wait")
}

/// Read every record of every `log/*.jsonl` under `dir`. Panics on an unparsable line.
pub fn records(dir: &Path) -> Vec<Value> {
    let log = dir.join("log");
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&log) else {
        return out;
    };
    let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    files.sort();
    for f in files {
        if f.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        for line in std::fs::read_to_string(&f).expect("read log").lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push(serde_json::from_str(line).expect("log line must be JSON"));
        }
    }
    out
}

/// Today's date (UTC) as YYYY-MM-DD, computed without extra deps.
pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    let z = secs.div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// A well-formed record line for seeding a log.
pub fn seed_line(kind: &str) -> String {
    format!(
        "{{\"v\":1,\"ts\":\"{}T00:00:00Z\",\"kind\":\"{kind}\",\"source\":\"manual\",\"project\":\"p\",\"session\":\"s\",\"parse\":\"ok\",\"detail\":{{\"note\":\"n\"}}}}",
        today_utc()
    )
}

/// Write `lines` as today's log file under `dir/log/`.
pub fn seed_log(dir: &Path, lines: &[String]) {
    let log = dir.join("log");
    std::fs::create_dir_all(&log).expect("mkdir log");
    let mut body = lines.join("\n");
    body.push('\n');
    std::fs::write(log.join(format!("{}.jsonl", today_utc())), body).expect("write log");
}
