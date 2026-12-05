//! P2 operations contract tests (independent author, RED before
//! implementation): `hostaudit deps scan-all`, the daily stanza task and the
//! deps part of the SessionStart line.
//!
//! Contract names the implementer must follow (chosen by the test author where
//! the spec was open; state dir = `~/.hostaudit`, HOME-based):
//! * `hostaudit deps scan-all` (no args). Targets file
//!   `~/.hostaudit/deps-targets.json` = JSON array of repo path strings.
//!   Missing / empty array / unparsable / non-array => exit 1 and nothing is
//!   reported clean. Each target is scanned exactly like
//!   `deps scan <target>` (one OSV querybatch per target); a target that
//!   cannot be scanned (unreadable path) is recorded as `undetermined` and
//!   the remaining targets are still scanned. Exit 0 only if every target is
//!   `clean`/`not_applicable`, else 1.
//! * Reports file `~/.hostaudit/deps-reports.jsonl`, appended (never
//!   truncated), one JSON row per target per run:
//!   `{"repo": <path string as in the targets file>, "status":
//!   "clean|not_applicable|violation|undetermined", "counts": {"violation":n,
//!   "undetermined":n,"clean":n,"not_applicable":n}, "time": <unix secs>}`
//!   (counts are per finding).
//! * `hostaudit daily-task --print` gains a `[[task]]` whose command is
//!   `<same absolute stable exe as the other tasks> deps scan-all`.
//! * `hostaudit session-start` still emits ONE `systemMessage` line; after the
//!   existing host part it appends a deps segment starting with `deps` that
//!   counts the newest row per repo by status:
//!   `deps: <V> violation / <U> undetermined / <C> clean`. No / unreadable
//!   report file => the segment contains `UNKNOWN`. Staleness is PER REPO: if
//!   the newest row of ANY repo is older than the stale threshold the segment
//!   contains `STALE` (fresh repos cannot hide a repo whose scans stopped).
//!   The threshold is env `HOSTAUDIT_DEPS_STALE_HOURS` (default > 24h, well
//!   under 30 days). A row that cannot be read (garbage line) mixed with
//!   valid rows is never dropped silently: the segment then contains
//!   `UNKNOWN` (the valid rows' counts may still be shown).
//!
//! Every test sets/clears HOME, GOPRIVATE, GONOPROXY, GONOSUMDB; no network.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::TempDir;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

struct Env {
    _tmp: TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir_all(root.join("home/.hostaudit")).unwrap();
        fs::create_dir_all(root.join("osv")).unwrap();
        fs::write(
            root.join("kev.json"),
            json!({"vulnerabilities": [{"cveID": "CVE-2099-0001"}]}).to_string(),
        )
        .unwrap();
        Env { _tmp: tmp, root }
    }
    fn home(&self) -> PathBuf {
        self.root.join("home")
    }
    fn state(&self) -> PathBuf {
        self.home().join(".hostaudit")
    }
    fn targets_file(&self) -> PathBuf {
        self.state().join("deps-targets.json")
    }
    fn reports_file(&self) -> PathBuf {
        self.state().join("deps-reports.jsonl")
    }
    /// A repo with one crates.io package in Cargo.lock.
    fn repo(&self, name: &str) -> PathBuf {
        let d = self.root.join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(
            d.join("Cargo.lock"),
            format!(
                "version = 3\n\n[[package]]\nname = \"dep\"\nversion = \"1.0.0\"\nsource = \"{CRATES_IO}\"\n"
            ),
        )
        .unwrap();
        d
    }
    fn set_targets(&self, targets: &[PathBuf]) {
        let v: Vec<String> = targets
            .iter()
            .map(|p| p.to_str().unwrap().to_string())
            .collect();
        fs::write(self.targets_file(), json!(v).to_string()).unwrap();
    }
    fn osv_clean(&self) {
        fs::write(self.root.join("osv/querybatch.json"), r#"{"results":[{}]}"#).unwrap();
    }
    fn osv_vulnerable(&self) {
        fs::write(
            self.root.join("osv/querybatch.json"),
            json!({"results": [{"vulns": [{"id": "RUSTSEC-2099-0001",
                "modified": "2026-01-01T00:00:00Z"}]}]})
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(self.root.join("osv/vulns")).unwrap();
        fs::write(
            self.root.join("osv/vulns/RUSTSEC-2099-0001.json"),
            json!({"id": "RUSTSEC-2099-0001", "aliases": ["CVE-2099-0001"],
                   "summary": "x", "affected": [], "database_specific": {},
                   "severity": []})
            .to_string(),
        )
        .unwrap();
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hostaudit"));
        c.args(args)
            .env_clear()
            .env("HOME", self.home())
            .env("PATH", "/usr/bin:/bin")
            .env(
                "HOSTAUDIT_OSV_API_URL",
                format!("file://{}", self.root.join("osv").display()),
            )
            .env(
                "HOSTAUDIT_KEV_URL",
                format!("file://{}", self.root.join("kev.json").display()),
            )
            .env_remove("GOPRIVATE")
            .env_remove("GONOPROXY")
            .env_remove("GONOSUMDB")
            .current_dir(&self.root);
        c
    }
    fn scan_all(&self) -> (i32, String) {
        let out = self.cmd(&["deps", "scan-all"]).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code().unwrap_or(-1), text)
    }
    fn rows(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.reports_file()).unwrap_or_default();
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad row {l}: {e}")))
            .collect()
    }
    fn row_for<'a>(&self, rows: &'a [Value], repo: &PathBuf) -> &'a Value {
        rows.iter()
            .find(|r| r["repo"] == repo.to_str().unwrap())
            .unwrap_or_else(|| panic!("no row for {repo:?} in {rows:?}"))
    }
}

// ------------------------------------------------------------- scan-all

#[test]
fn scan_all_without_targets_file_exits_1() {
    let e = Env::new();
    let (code, text) = e.scan_all();
    assert_eq!(code, 1, "{text}");
    assert!(e.rows().is_empty(), "no row may be written: {text}");
}

#[test]
fn scan_all_with_empty_targets_exits_1() {
    let e = Env::new();
    fs::write(e.targets_file(), "[]").unwrap();
    let (code, text) = e.scan_all();
    assert_eq!(code, 1, "{text}");
}

#[test]
fn scan_all_with_unparsable_targets_exits_1() {
    let e = Env::new();
    for body in ["{ not json", r#"{"not":"an array"}"#] {
        fs::write(e.targets_file(), body).unwrap();
        let (code, text) = e.scan_all();
        assert_eq!(code, 1, "{body}: {text}");
    }
}

#[test]
fn scan_all_appends_one_row_per_target() {
    let e = Env::new();
    let a = e.repo("repo-a");
    let b = e.repo("repo-b");
    e.set_targets(&[a.clone(), b.clone()]);
    e.osv_clean();
    let before = now();
    let (code, text) = e.scan_all();
    assert_eq!(code, 0, "{text}");
    let rows = e.rows();
    assert_eq!(rows.len(), 2, "{rows:?}");
    for r in [&a, &b] {
        let row = e.row_for(&rows, r);
        assert_eq!(row["status"], "clean", "{row}");
        assert_eq!(row["counts"]["clean"], 1, "{row}");
        assert_eq!(row["counts"]["violation"], 0, "{row}");
        assert_eq!(row["counts"]["undetermined"], 0, "{row}");
        let t = row["time"].as_u64().unwrap_or(0);
        assert!(t >= before && t <= now() + 5, "time {t} not current: {row}");
    }
}

#[test]
fn scan_all_appends_and_never_truncates() {
    let e = Env::new();
    let a = e.repo("repo-a");
    e.set_targets(&[a]);
    e.osv_clean();
    assert_eq!(e.scan_all().0, 0);
    assert_eq!(e.scan_all().0, 0);
    assert_eq!(e.rows().len(), 2);
}

#[test]
fn scan_all_records_a_violation_and_exits_1() {
    let e = Env::new();
    let a = e.repo("repo-a");
    e.set_targets(std::slice::from_ref(&a));
    e.osv_vulnerable();
    let (code, text) = e.scan_all();
    assert_eq!(code, 1, "{text}");
    let rows = e.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = e.row_for(&rows, &a);
    assert_eq!(row["status"], "violation", "{row}");
    assert_eq!(row["counts"]["violation"], 1, "{row}");
}

#[test]
fn scan_all_with_one_unreadable_target_exits_1_but_scans_the_rest() {
    let e = Env::new();
    let good = e.repo("repo-good");
    let gone = e.root.join("no-such-repo");
    e.set_targets(&[gone.clone(), good.clone()]);
    e.osv_clean();
    let (code, text) = e.scan_all();
    assert_eq!(code, 1, "{text}");
    let rows = e.rows();
    assert_eq!(rows.len(), 2, "one row per target: {rows:?}");
    assert_eq!(e.row_for(&rows, &good)["status"], "clean", "{rows:?}");
    assert_eq!(
        e.row_for(&rows, &gone)["status"],
        "undetermined",
        "{rows:?}"
    );
}

// ------------------------------------------------------------ daily task

#[test]
fn daily_stanza_has_a_deps_scan_all_task_with_the_same_stable_exe() {
    let e = Env::new();
    let out = e.cmd(&["daily-task", "--print"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let cmds: Vec<String> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("command = "))
        .map(|c| c.trim_matches('"').to_string())
        .collect();
    let exe_of = |c: &str| c.split_whitespace().next().unwrap_or("").to_string();
    let audit = cmds
        .iter()
        .find(|c| c.ends_with(" audit"))
        .unwrap_or_else(|| panic!("no audit task in:\n{text}"));
    let deps = cmds
        .iter()
        .find(|c| c.ends_with(" deps scan-all"))
        .unwrap_or_else(|| panic!("no `deps scan-all` task in:\n{text}"));
    assert_eq!(exe_of(deps), exe_of(audit), "{text}");
    assert!(
        std::path::Path::new(exe_of(deps).trim_matches('\'')).is_absolute(),
        "{text}"
    );
}

// --------------------------------------------------------- session-start

/// Seed a fresh host report so the host part of the line is not UNKNOWN.
fn seed_host(e: &Env) {
    let row = json!({"id": "host-1", "verdict": "clean", "time": now() as i64});
    fs::write(e.state().join("reports.jsonl"), format!("{row}\n")).unwrap();
}

fn row(repo: &str, status: &str, time: u64) -> String {
    format!(
        "{}\n",
        json!({"repo": repo, "status": status, "time": time,
               "counts": {"violation": 0, "undetermined": 0, "clean": 0, "not_applicable": 0}})
    )
}

/// (whole message, deps segment = from the first `deps` on).
fn session(e: &Env, stale_hours: Option<&str>) -> (String, String) {
    let mut c = e.cmd(&["session-start"]);
    if let Some(h) = stale_hours {
        c.env("HOSTAUDIT_DEPS_STALE_HOURS", h);
    }
    let out: Output = c.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert_eq!(
        stdout.trim().lines().count(),
        1,
        "exactly one line expected: {stdout:?}"
    );
    let v: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout:?}"));
    let msg = v["systemMessage"].as_str().unwrap_or("").to_string();
    assert!(!msg.contains('\n'), "message must be one line: {msg:?}");
    let seg = msg
        .find("deps")
        .map(|i| msg[i..].to_string())
        .unwrap_or_default();
    (msg, seg)
}

#[test]
fn session_line_without_deps_report_says_deps_unknown() {
    let e = Env::new();
    seed_host(&e);
    let (msg, seg) = session(&e, None);
    assert!(msg.contains("deps"), "no deps part: {msg}");
    assert!(seg.contains("UNKNOWN"), "deps part must be UNKNOWN: {msg}");
}

#[test]
fn session_line_with_unreadable_deps_report_says_deps_unknown() {
    let e = Env::new();
    seed_host(&e);
    // a directory where the report file should be: unreadable as a file
    fs::create_dir_all(e.reports_file()).unwrap();
    let (msg, seg) = session(&e, None);
    assert!(seg.contains("UNKNOWN"), "{msg}");
    // and a file with no readable row is not a clean report either
    let e2 = Env::new();
    seed_host(&e2);
    fs::write(e2.reports_file(), "garbage, not json\n").unwrap();
    let (msg2, seg2) = session(&e2, None);
    assert!(seg2.contains("UNKNOWN"), "{msg2}");
}

#[test]
fn session_line_with_old_deps_report_is_stale() {
    let e = Env::new();
    seed_host(&e);
    let thirty_days = 30 * 24 * 3600;
    fs::write(e.reports_file(), row("/r/a", "clean", now() - thirty_days)).unwrap();
    let (msg, seg) = session(&e, None);
    assert!(seg.contains("STALE"), "{msg}");
}

#[test]
fn session_line_stale_threshold_env_is_honoured() {
    let e = Env::new();
    seed_host(&e);
    fs::write(e.reports_file(), row("/r/a", "clean", now() - 2 * 3600)).unwrap();
    let (msg, seg) = session(&e, Some("1"));
    assert!(seg.contains("STALE"), "2h old with 1h threshold: {msg}");
    let (msg2, seg2) = session(&e, Some("100"));
    assert!(
        !seg2.contains("STALE") && !seg2.contains("UNKNOWN"),
        "2h old with 100h threshold must show counts: {msg2}"
    );
}

#[test]
fn session_line_fresh_deps_report_shows_counts_of_newest_row_per_repo() {
    let e = Env::new();
    seed_host(&e);
    let t = now();
    let rows = [
        row("/r/old-bad", "violation", t - 600),
        row("/r/old-bad", "clean", t - 60), // newer row supersedes
        row("/r/bad", "violation", t - 120),
        row("/r/unk", "undetermined", t - 90),
        row("/r/unk2", "undetermined", t - 80),
        row("/r/ok", "clean", t - 30),
    ]
    .concat();
    fs::write(e.reports_file(), rows).unwrap();
    let (msg, seg) = session(&e, None);
    assert!(
        !seg.contains("STALE") && !seg.contains("UNKNOWN"),
        "fresh report: {msg}"
    );
    assert!(seg.contains("1 violation"), "{msg}");
    assert!(seg.contains("2 undetermined"), "{msg}");
    assert!(seg.contains("2 clean"), "{msg}");
}

#[test]
fn session_line_one_stale_repo_is_not_hidden_by_fresh_ones() {
    let e = Env::new();
    seed_host(&e);
    let t = now();
    let rows = [
        row("/r/fresh1", "clean", t - 60),
        row("/r/stopped", "clean", t - 2 * 3600),
        row("/r/fresh2", "clean", t - 30),
    ]
    .concat();
    fs::write(e.reports_file(), rows).unwrap();
    let (msg, seg) = session(&e, Some("1"));
    assert!(seg.contains("STALE"), "{msg}");
}

#[test]
fn session_line_garbage_row_among_valid_rows_is_not_silently_dropped() {
    let e = Env::new();
    seed_host(&e);
    let t = now();
    let rows = format!(
        "{}this is not json\n{}",
        row("/r/a", "clean", t - 60),
        row("/r/b", "clean", t - 30)
    );
    fs::write(e.reports_file(), rows).unwrap();
    let (msg, seg) = session(&e, None);
    assert!(seg.contains("UNKNOWN"), "{msg}");
}

#[test]
fn session_line_keeps_the_existing_host_part() {
    let e = Env::new();
    seed_host(&e);
    fs::write(e.reports_file(), row("/r/a", "clean", now())).unwrap();
    let (msg, _seg) = session(&e, None);
    assert!(
        msg.contains("hostaudit: 0 violation / 0 undetermined / 0 warning"),
        "host part changed: {msg}"
    );
}
