//! cvewatch P1 — public API skeleton (STUBS ONLY; the logic is implemented by a
//! different agent against `tests/p1_contract.rs`, CLAUDE.md §2(a)).
//!
//! # Env seam (the contract the tests drive)
//!
//! * `CVEWATCH_HOME` — state/cache dir. Files, all under it:
//!   * `cache/osv.json`: `{"fetched_at": <unix secs>, "packages": {"<name>@<version>":
//!     {"osv_ids": ["RUSTSEC-..."], "cves": ["CVE-..."]}}}`
//!   * `cache/kev.json`: `{"fetched_at": <unix secs>, "cves": ["CVE-..."]}`
//!   * `last-osv-query.json`: the exact JSON body of the last querybatch request
//!     (written on every scan that queries OSV, even if the fetch then fails).
//! * `CVEWATCH_OSV_URL` — OSV base URL. `https://...` is fetched over the network;
//!   `file://<dir>` reads `<dir>/querybatch.json` (batch response) and
//!   `<dir>/vulns/<id>.json` (details). A missing/unreadable/malformed file is a
//!   failed fetch.
//! * `CVEWATCH_KEV_URL` — KEV feed URL; `file://<path>` reads that JSON file.
//! * `CVEWATCH_MAX_AGE_HOURS` — cache max age (default 24). A cache whose
//!   `fetched_at` is older than this (or absent/unreadable) is NOT usable.
//!
//! # Semantics
//!
//! A failed fetch falls back to a fresh-enough cache, otherwise the affected
//! findings are `undetermined` (OSV) / `kev: unknown` (KEV). Never clean, never
//! `kev: no`, from a failure. Only crates.io packages are sent to OSV; git,
//! path (no `source`) and other-registry packages are `undetermined` with a
//! reason containing "not queried".
//!
//! # CLI / exit codes
//!
//! `cvewatch scan <repo> [--json]`: exit 0 = clean or not_applicable; 1 =
//! violation or undetermined; 2 = usage error.

use harness_core::verdict::Verdict;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 4-valued per-package / overall status. JSON spelling is snake_case:
/// `clean`, `not_applicable`, `violation`, `undetermined`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Clean,
    NotApplicable,
    Violation,
    Undetermined,
}

/// KEV membership: `yes` / `no` / `unknown` (feed unavailable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kev {
    Yes,
    No,
    Unknown,
}

/// Where a lockfile package comes from (decides whether it may go to OSV).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    CratesIo,
    Git,
    Path,
    OtherRegistry,
}

/// One `[[package]]` of a Cargo.lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub source: Source,
}

/// Per-package result. JSON: `package`, `version`, `status`, `osv_ids`, `kev`, `reason`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub package: String,
    pub version: String,
    pub status: Status,
    pub osv_ids: Vec<String>,
    pub kev: Kev,
    pub reason: String,
}

/// Whole-scan report. JSON: `repo`, `status` (overall, worst of findings;
/// `not_applicable` when there is no Cargo.lock), `findings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub repo: String,
    pub status: Status,
    pub findings: Vec<Finding>,
}

/// The state dir from `CVEWATCH_HOME`.
pub fn home_dir() -> PathBuf {
    unimplemented!("cvewatch::home_dir")
}

/// Fetch a feed body: `file://` path or http(s) URL. Err = failed fetch.
pub fn fetch_text(_url: &str) -> Result<String, String> {
    unimplemented!("cvewatch::fetch_text")
}

/// Parse a Cargo.lock. Err = unparsable (caller reports `undetermined`).
pub fn parse_cargo_lock(_text: &str) -> Result<Vec<Package>, String> {
    unimplemented!("cvewatch::parse_cargo_lock")
}

/// Scan a repo directory (see the module docs for semantics).
pub fn scan(_repo: &Path) -> Report {
    unimplemented!("cvewatch::scan")
}

/// Map a report to a gate verdict (violation/undetermined must not be Clean).
pub fn verdict_of(_report: &Report) -> Verdict {
    unimplemented!("cvewatch::verdict_of")
}

/// CLI entry. Returns the process exit code (0 / 1 / 2).
pub fn run(_args: &[String]) -> i32 {
    unimplemented!("cvewatch::run")
}
