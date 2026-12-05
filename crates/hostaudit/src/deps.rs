//! `hostaudit deps scan` / `deps scan-all` (folded in from the former
//! cvewatch, ruling 2026-12-06) — scans a repo's lockfiles against OSV and
//! CISA KEV with fail-closed feeds; driven by `tests/deps_p1_contract.rs`,
//! `tests/deps_p2_lockfiles.rs` and `tests/deps_p2_ops.rs`. A failed/empty/
//! unparsable feed or lockfile is never clean. Fetching, cache freshness and
//! KEV parsing are the shared implementations in `feeds.rs`; lockfile
//! discovery/parsing and the per-package disposition are in `lockfiles.rs`;
//! this module adds the OSV querybatch flow, its cache layout, `scan-all`, the
//! reports file and the SessionStart segment. Digest and propose are not
//! implemented.
//!
//! # Lockfiles (recursive; `node_modules`, `target`, `.git`, `vendor`, `.venv` skipped)
//!
//! `Cargo.lock`, `package-lock.json` (lockfileVersion 2/3 via `packages`; 1 is
//! unsupported), `pnpm-lock.yaml`, `yarn.lock` (v1), `poetry.lock`, `uv.lock`,
//! `requirements*.txt`, `go.mod`. Gemfile.lock, composer.lock and other
//! lockfile types are reported `undetermined` (`unsupported`), never skipped.
//! Only public-registry packages (crates.io, registry.npmjs.org, PyPI, the Go
//! proxy) have name+version sent to OSV; workspace members are
//! `not_applicable`; everything else is `undetermined` with a reason starting
//! `not queried`. No lockfile at all is `not_applicable`.
//!
//! # Env seam (the contract the tests drive)
//!
//! * `HOME` — `~/.hostaudit` is the state/cache dir (hostaudit's state-dir
//!   seam, `Ctx::state_dir`). Files, all under it:
//!   * `cache/osv.json`: `{"fetched_at": <unix secs>, "packages": {"<key>":
//!     {"osv_ids": ["RUSTSEC-..."], "cves": ["CVE-..."]}}}` where `<key>` is
//!     `<name>@<version>` for crates.io and `<ecosystem>/<name>@<version>` otherwise
//!   * KEV uses hostaudit's shared `kev-cache/kev.json` (`feeds::load_kev`).
//!   * `last-osv-query.json`: the exact JSON body of the last querybatch request
//!     (written on every scan that queries OSV, even if the fetch then fails).
//!   * `deps-targets.json` (array of repo paths) and `deps-reports.jsonl`
//!     (append-only; one row per target per `scan-all` run).
//! * `HOSTAUDIT_OSV_API_URL` — OSV API base URL (distinct from
//!   `HOSTAUDIT_OSV_URL`, the ecosystem-dump feed). `https://...` is fetched
//!   over the network; `file://<dir>` reads `<dir>/querybatch.json` (batch
//!   response) and `<dir>/vulns/<id>.json` (details). A missing/unreadable/
//!   malformed file is a failed fetch.
//! * `HOSTAUDIT_KEV_URL` — KEV feed URL (shared with the other subcommands);
//!   `file://<path>` reads that JSON file.
//! * `HOSTAUDIT_MAX_AGE_HOURS` — cache max age for every feed (default 24,
//!   clamped to 1..=168; parsed in `config`).
//! * `HOSTAUDIT_DEPS_STALE_HOURS` — SessionStart staleness threshold per repo
//!   (default 36h; an unparsable or non-positive value means 1h, the
//!   restrictive side).
//!
//! A failed OSV fetch falls back to a fresh `cache/osv.json` entry; otherwise
//! findings are `undetermined` (OSV) / `kev: unknown` (KEV). Never clean,
//! never `kev: no`, from a failure.
//!
//! # CLI / exit codes
//!
//! `hostaudit deps scan <repo> [--json]`: exit 0 = clean or not_applicable; 1 =
//! violation or undetermined; 2 = usage error (clap). `hostaudit deps
//! scan-all`: scans `deps-targets.json`, exit 0 only if every target is clean
//! or not_applicable.

use crate::config::Ctx;
use crate::feeds::{fetch_text, is_http, post_json, read_stamped, write_json_atomic};
use crate::finding::{print_err, print_out};
use crate::lockfiles::{self, Disp, Pkg};
use harness_core::verdict::{Required, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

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

/// Per-package result. JSON: `package`, `version`, `status`, `osv_ids`, `kev`,
/// `reason`, plus `ecosystem` and `lockfile` (repo-relative) for P2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub package: String,
    pub version: String,
    pub status: Status,
    pub osv_ids: Vec<String>,
    pub kev: Kev,
    pub reason: String,
    #[serde(default)]
    pub ecosystem: String,
    #[serde(default)]
    pub lockfile: String,
}

/// Whole-scan report. JSON: `repo`, `status` (overall: violation >
/// undetermined > clean; `not_applicable` when nothing is left to check),
/// `findings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub repo: String,
    pub status: Status,
    pub findings: Vec<Finding>,
}

// ---------------------------------------------------------------- feeds

const DEFAULT_OSV_URL: &str = "https://api.osv.dev";
/// `cache/<name>` under the state dir: return it iff it parses and is fresh
/// enough (shared freshness rule, `feeds::read_stamped`).
fn read_cache(ctx: &Ctx, name: &str) -> Result<Value, String> {
    let path = ctx.state_dir().join("cache").join(name);
    read_stamped(&path, ctx.now, ctx.osv_max_age_secs).map(|(v, _)| v)
}

/// Cache writes only feed the fallback path; a failure is surfaced on stderr
/// (the scan result itself is not affected by it).
fn write_cache(ctx: &Ctx, name: &str, body: Value) {
    let mut body = body;
    body["fetched_at"] = Value::from(ctx.now);
    if let Err(e) = write_json_atomic(&ctx.state_dir().join("cache").join(name), &body) {
        print_err(&format!("hostaudit deps: warning: {e}"));
    }
}

/// A vuln id is used in a URL / file path, so only a conservative charset passes.
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        && !id.starts_with('.')
}

struct BatchEntry {
    ids: Vec<String>,
    truncated: bool,
}

fn parse_batch(text: &str, expected: usize) -> Result<Vec<BatchEntry>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("querybatch: {e}"))?;
    let results = v
        .get("results")
        .and_then(Value::as_array)
        .ok_or("querybatch: no `results` array")?;
    if results.len() != expected {
        return Err(format!(
            "querybatch: {} results for {expected} queries",
            results.len()
        ));
    }
    let mut out = Vec::with_capacity(expected);
    for (i, r) in results.iter().enumerate() {
        let obj = r
            .as_object()
            .ok_or_else(|| format!("querybatch: result #{i} is not an object"))?;
        let mut ids = Vec::new();
        match obj.get("vulns") {
            None => {}
            Some(vs) => {
                let arr = vs
                    .as_array()
                    .ok_or_else(|| format!("querybatch: result #{i} `vulns` is not an array"))?;
                for x in arr {
                    let id = x
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("querybatch: result #{i} has a vuln without id"))?;
                    ids.push(id.to_string());
                }
            }
        }
        out.push(BatchEntry {
            ids,
            truncated: obj.contains_key("next_page_token"),
        });
    }
    Ok(out)
}

fn fetch_batch(base: &str, body: &str, expected: usize) -> Result<Vec<BatchEntry>, String> {
    let text = if let Some(dir) = base.strip_prefix("file://") {
        fetch_text(&format!("file://{dir}/querybatch.json"))?
    } else if is_http(base) {
        post_json(&format!("{base}/v1/querybatch"), body)?
    } else {
        return Err(format!("unsupported OSV URL {base:?}"));
    };
    parse_batch(&text, expected)
}

/// CVE aliases of one vuln (its own id counts when it is a CVE).
fn fetch_vuln_cves(base: &str, id: &str) -> Result<Vec<String>, String> {
    if !safe_id(id) {
        return Err(format!("unsafe vuln id {id:?}"));
    }
    let text = if let Some(dir) = base.strip_prefix("file://") {
        fetch_text(&format!("file://{dir}/vulns/{id}.json"))?
    } else if is_http(base) {
        fetch_text(&format!("{base}/v1/vulns/{id}"))?
    } else {
        return Err(format!("unsupported OSV URL {base:?}"));
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("vuln {id}: {e}"))?;
    if !v.is_object() {
        return Err(format!("vuln {id}: not an object"));
    }
    let mut cves = Vec::new();
    if id.starts_with("CVE-") {
        cves.push(id.to_string());
    }
    match v.get("aliases") {
        None => {}
        Some(a) => {
            let arr = a
                .as_array()
                .ok_or_else(|| format!("vuln {id}: `aliases` is not an array"))?;
            for x in arr {
                let s = x
                    .as_str()
                    .ok_or_else(|| format!("vuln {id}: non-string alias"))?;
                if s.starts_with("CVE-") && !cves.iter().any(|c| c == s) {
                    cves.push(s.to_string());
                }
            }
        }
    }
    Ok(cves)
}

/// What OSV (or its cache) said about one queried package.
enum Osv {
    /// `cves = None`: the details could not be read, so the aliases are unknown.
    Known {
        ids: Vec<String>,
        cves: Option<Vec<String>>,
    },
    Unknown(String),
}

fn pkg_key(p: &Pkg) -> String {
    match p.eco {
        lockfiles::Eco::Crates => format!("{}@{}", p.name, p.version),
        e => format!("{}/{}@{}", e.osv(), p.name, p.version),
    }
}

fn from_cache(ctx: &Ctx, queried: &[&Pkg], why: &str) -> Vec<Osv> {
    let cache = match read_cache(ctx, "osv.json") {
        Ok(c) => c,
        Err(e) => {
            let r = format!("OSV fetch failed ({why}); {e}");
            return queried.iter().map(|_| Osv::Unknown(r.clone())).collect();
        }
    };
    queried
        .iter()
        .map(|p| {
            let key = pkg_key(p);
            let Some(e) = cache.get("packages").and_then(|m| m.get(&key)) else {
                return Osv::Unknown(format!("OSV fetch failed ({why}); {key} not in cache"));
            };
            let strs = |k: &str| -> Option<Vec<String>> {
                e.get(k)?
                    .as_array()?
                    .iter()
                    .map(|x| x.as_str().map(str::to_string))
                    .collect()
            };
            match (strs("osv_ids"), strs("cves")) {
                (Some(ids), Some(cves)) => Osv::Known {
                    ids,
                    cves: Some(cves),
                },
                _ => Osv::Unknown(format!("OSV cache entry for {key} is malformed")),
            }
        })
        .collect()
}

fn query_osv(ctx: &Ctx, queried: &[&Pkg]) -> Vec<Osv> {
    let base_raw =
        std::env::var("HOSTAUDIT_OSV_API_URL").unwrap_or_else(|_| DEFAULT_OSV_URL.into());
    let base = base_raw.trim_end_matches('/');
    let queries: Vec<Value> = queried
        .iter()
        .map(|p| {
            serde_json::json!({
                "package": {"name": p.name, "ecosystem": p.eco.osv()},
                "version": p.version,
            })
        })
        .collect();
    let body = serde_json::json!({ "queries": queries });
    // Record exactly what is about to leave the machine, before fetching.
    if let Err(e) = write_json_atomic(&ctx.state_dir().join("last-osv-query.json"), &body) {
        print_err(&format!("hostaudit deps: warning: {e}"));
    }
    let batch = match fetch_batch(base, &body.to_string(), queried.len()) {
        Ok(b) => b,
        Err(e) => return from_cache(ctx, queried, &e),
    };
    let mut details: HashMap<String, Result<Vec<String>, String>> = HashMap::new();
    let mut out = Vec::with_capacity(queried.len());
    for e in batch {
        if e.truncated {
            out.push(Osv::Unknown(
                "OSV result is paginated (next_page_token); remaining vulns not read".into(),
            ));
            continue;
        }
        let mut cves = Some(Vec::new());
        for id in &e.ids {
            let r = details
                .entry(id.clone())
                .or_insert_with(|| fetch_vuln_cves(base, id));
            match (r, cves.as_mut()) {
                (Ok(c), Some(acc)) => acc.extend(c.iter().cloned()),
                _ => cves = None,
            }
        }
        out.push(Osv::Known { ids: e.ids, cves });
    }
    let mut pk = serde_json::Map::new();
    for (p, o) in queried.iter().zip(&out) {
        if let Osv::Known {
            ids,
            cves: Some(cves),
        } = o
        {
            pk.insert(
                pkg_key(p),
                serde_json::json!({"osv_ids": ids, "cves": cves}),
            );
        }
    }
    write_cache(ctx, "osv.json", serde_json::json!({ "packages": pk }));
    out
}

/// The KEV CVE set via the one shared loader (`feeds::load_kev`: feed or a
/// fresh `kev-cache/kev.json`); Err = unknown.
fn load_kev(ctx: &Ctx) -> Result<HashSet<String>, String> {
    crate::feeds::load_kev(ctx).map(|f| f.data.into_iter().collect())
}

// ----------------------------------------------------------------- scan

fn mk_finding(
    p: &Pkg,
    lockfile: &str,
    status: Status,
    kev: Kev,
    ids: Vec<String>,
    reason: String,
) -> Finding {
    Finding {
        package: p.name.clone(),
        version: p.version.clone(),
        status,
        osv_ids: ids,
        kev,
        reason,
        ecosystem: p.eco.osv().to_string(),
        lockfile: lockfile.to_string(),
    }
}

/// A whole-file / whole-repo problem (unparsable, unreadable, unsupported).
fn file_finding(name: &str, reason: String) -> Finding {
    Finding {
        package: name.to_string(),
        version: String::new(),
        status: Status::Undetermined,
        osv_ids: Vec::new(),
        kev: Kev::Unknown,
        reason,
        ecosystem: String::new(),
        lockfile: name.to_string(),
    }
}

/// violation > undetermined > clean; no clean finding left (none at all, or
/// only not_applicable ones) = not_applicable.
fn overall(findings: &[Finding]) -> Status {
    if findings.iter().any(|f| f.status == Status::Violation) {
        Status::Violation
    } else if findings.iter().any(|f| f.status == Status::Undetermined) {
        Status::Undetermined
    } else if findings.iter().any(|f| f.status == Status::Clean) {
        Status::Clean
    } else {
        Status::NotApplicable
    }
}

fn report_of(repo: &Path, findings: Vec<Finding>) -> Report {
    Report {
        repo: repo.display().to_string(),
        status: overall(&findings),
        findings,
    }
}

/// Scan a repo directory (see the module docs for semantics).
pub fn scan(ctx: &Ctx, repo: &Path) -> Report {
    let disc = match lockfiles::discover(repo) {
        Ok(d) => d,
        Err(e) => {
            return report_of(
                repo,
                vec![file_finding(
                    &repo.display().to_string(),
                    format!("repo cannot be scanned: {e}"),
                )],
            )
        }
    };
    let mut findings: Vec<Finding> = disc
        .errors
        .iter()
        .map(|e| file_finding("(directory walk)", format!("incomplete walk: {e}")))
        .collect();

    // (lockfile, package) in discovery order; whole-file failures go straight
    // to findings.
    let mut all: Vec<(String, Pkg)> = Vec::new();
    for f in &disc.files {
        match lockfiles::parse(f, &disc.files) {
            Ok(pkgs) => all.extend(pkgs.into_iter().map(|p| (f.rel.clone(), p))),
            Err(e) => findings.push(file_finding(&f.rel, e)),
        }
    }

    // One query per distinct sendable package.
    let mut seen: HashSet<(lockfiles::Eco, String, String)> = HashSet::new();
    let mut queried: Vec<&Pkg> = Vec::new();
    for (_, p) in &all {
        if p.disp == Disp::Send && seen.insert(lockfiles::dedupe_key(p)) {
            queried.push(p);
        }
    }
    let osv: Vec<Osv> = if queried.is_empty() {
        Vec::new()
    } else {
        query_osv(ctx, &queried)
    };
    // KEV only classifies CVEs OSV reported: load it lazily.
    let any_vuln = osv
        .iter()
        .any(|o| matches!(o, Osv::Known { ids, .. } if !ids.is_empty()));
    let kev = if any_vuln { Some(load_kev(ctx)) } else { None };
    let mut by_key: HashMap<(lockfiles::Eco, String, String), &Osv> = HashMap::new();
    for (p, o) in queried.iter().zip(osv.iter()) {
        by_key.insert(lockfiles::dedupe_key(p), o);
    }

    let mut emitted: HashSet<(lockfiles::Eco, String, String, String)> = HashSet::new();
    for (lock, p) in &all {
        let (k0, k1, k2) = lockfiles::dedupe_key(p);
        let tag = match &p.disp {
            Disp::Send => "send".to_string(),
            Disp::Na(r) => format!("na:{r}"),
            Disp::Undet(r) => format!("undet:{r}"),
        };
        if !emitted.insert((k0, k1, k2, tag)) {
            continue;
        }
        let f = match &p.disp {
            Disp::Na(r) => mk_finding(
                p,
                lock,
                Status::NotApplicable,
                Kev::No,
                Vec::new(),
                r.clone(),
            ),
            Disp::Undet(r) => mk_finding(
                p,
                lock,
                Status::Undetermined,
                Kev::Unknown,
                Vec::new(),
                r.clone(),
            ),
            Disp::Send => match by_key.get(&lockfiles::dedupe_key(p)) {
                None => mk_finding(
                    p,
                    lock,
                    Status::Undetermined,
                    Kev::Unknown,
                    Vec::new(),
                    "internal: no OSV result for queried package".into(),
                ),
                Some(o) => osv_finding(p, lock, o, &kev),
            },
        };
        findings.push(f);
    }
    report_of(repo, findings)
}

fn osv_finding(
    p: &Pkg,
    lock: &str,
    o: &Osv,
    kev: &Option<Result<HashSet<String>, String>>,
) -> Finding {
    match o {
        Osv::Unknown(r) => mk_finding(
            p,
            lock,
            Status::Undetermined,
            Kev::Unknown,
            Vec::new(),
            r.clone(),
        ),
        Osv::Known { ids, .. } if ids.is_empty() => mk_finding(
            p,
            lock,
            Status::Clean,
            Kev::No,
            Vec::new(),
            "no known vulnerabilities in OSV".into(),
        ),
        Osv::Known { ids, cves } => {
            let (k, note) = match (cves, kev) {
                (None, _) => (
                    Kev::Unknown,
                    "vuln details unreadable, aliases unknown; KEV unknown".to_string(),
                ),
                (Some(_), Some(Err(e))) => (Kev::Unknown, format!("KEV feed unavailable: {e}")),
                (Some(c), Some(Ok(set))) => {
                    if c.iter().any(|x| set.contains(x)) {
                        (Kev::Yes, "in CISA KEV (known exploited)".to_string())
                    } else {
                        (Kev::No, "not in CISA KEV".to_string())
                    }
                }
                (Some(_), None) => (Kev::Unknown, "KEV not consulted".to_string()),
            };
            let reason = format!("vulnerable: {}; {note}", ids.join(", "));
            mk_finding(p, lock, Status::Violation, k, ids.clone(), reason)
        }
    }
}

fn status_verdict(s: Status, what: &str) -> Verdict {
    match s {
        Status::Clean | Status::NotApplicable => Verdict::from_findings(Vec::new()),
        Status::Violation => Verdict::violation(what.to_string()),
        Status::Undetermined => Verdict::undetermined(what.to_string()),
    }
}

/// Map a report to a gate verdict (violation/undetermined must not be Clean).
pub fn verdict_of(report: &Report) -> Verdict {
    let per = report.findings.iter().map(|f| {
        status_verdict(
            f.status,
            &format!("{}@{}: {}", f.package, f.version, f.reason),
        )
    });
    let top = status_verdict(report.status, &format!("{}: overall status", report.repo));
    Verdict::worst_of(per.chain(std::iter::once(top)))
}

/// `hostaudit deps scan <repo> [--json]` body (argument parsing is clap's,
/// so usage errors exit 2 before this runs). Returns the exit code (0 / 1).
pub fn run_scan(ctx: &Ctx, repo: &Path, json: bool) -> i32 {
    let report = scan(ctx, repo);
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(s) => print_out(&s),
            Err(e) => {
                print_err(&format!("hostaudit deps: cannot serialize report: {e}"));
                return 1;
            }
        }
    } else {
        print_out(&format!("{}: {:?}", report.repo, report.status));
        for f in &report.findings {
            print_out(&format!(
                "  {} {} {:?} kev={:?} {}",
                f.package, f.version, f.status, f.kev, f.reason
            ));
        }
    }
    verdict_of(&report).exit_code(1)
}

// -------------------------------------------------------------- scan-all

const TARGETS_FILE: &str = "deps-targets.json";
const REPORTS_FILE: &str = "deps-reports.jsonl";

/// The targets list; every failure (missing, unparsable, not an array of
/// strings, empty) is an `Err`: nothing is reported clean.
fn load_targets(ctx: &Ctx) -> Result<Vec<String>, String> {
    let p = ctx.state_dir().join(TARGETS_FILE);
    let text = match harness_core::boundary::read_to_string(&p).require() {
        Required::Determined(Some(t)) => t,
        Required::Determined(None) => {
            return Err(format!(
                "{} does not exist (create it as a JSON array of repo paths)",
                p.display()
            ))
        }
        Required::Blocked(why) => return Err(format!("{} unreadable: {why}", p.display())),
    };
    let v: Vec<String> = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not a JSON array of strings: {e}", p.display()))?;
    if v.is_empty() {
        return Err(format!(
            "{} is empty: no repo would be checked",
            p.display()
        ));
    }
    Ok(v)
}

fn count_of(r: &Report, s: Status) -> usize {
    r.findings.iter().filter(|f| f.status == s).count()
}

fn append_row(ctx: &Ctx, row: &Value) -> Result<(), String> {
    use std::io::Write;
    let dir = ctx.state_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = dir.join(REPORTS_FILE);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(format!("{row}\n").as_bytes())
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// `hostaudit deps scan-all`: one report row per target, appended.
pub fn run_scan_all(ctx: &Ctx) -> i32 {
    let targets = match load_targets(ctx) {
        Ok(t) => t,
        Err(e) => {
            print_err(&format!(
                "hostaudit deps scan-all: UNDETERMINED — {e}; nothing was scanned"
            ));
            return 1;
        }
    };
    let mut code = 0;
    for t in &targets {
        let report = scan(ctx, Path::new(t));
        let row = serde_json::json!({
            "repo": t,
            "status": report.status,
            "counts": {
                "violation": count_of(&report, Status::Violation),
                "undetermined": count_of(&report, Status::Undetermined),
                "clean": count_of(&report, Status::Clean),
                "not_applicable": count_of(&report, Status::NotApplicable),
            },
            "time": ctx.now,
        });
        if let Err(e) = append_row(ctx, &row) {
            print_err(&format!(
                "hostaudit deps scan-all: cannot record the report for {t}: {e}"
            ));
            code = 1;
        }
        print_out(&format!("{t}: {:?}", report.status));
        if verdict_of(&report).exit_code(1) != 0 {
            code = 1;
        }
    }
    code
}

// ---------------------------------------------------------- session line

const STALE_HOURS_DEFAULT: i64 = 36;

fn stale_secs() -> i64 {
    let h = match std::env::var("HOSTAUDIT_DEPS_STALE_HOURS") {
        Ok(v) => v
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|h| *h >= 1)
            .unwrap_or(1),
        Err(_) => STALE_HOURS_DEFAULT,
    };
    h.saturating_mul(3600)
}

/// The deps part of the SessionStart line. Never silent: no report, an
/// unreadable report, a row that cannot be read, or a file with no readable
/// row all say UNKNOWN; any repo whose newest row is older than the
/// threshold says STALE.
pub fn session_segment(ctx: &Ctx) -> String {
    let p = ctx.state_dir().join(REPORTS_FILE);
    let text = match harness_core::boundary::read_to_string(&p).require() {
        Required::Determined(Some(t)) => t,
        Required::Determined(None) => {
            return "deps: no scan recorded yet — dependency CVE state UNKNOWN (fill ~/.hostaudit/deps-targets.json and run `hostaudit deps scan-all`)".to_string()
        }
        Required::Blocked(why) => {
            return format!("deps: report file unreadable — dependency CVE state UNKNOWN ({why})")
        }
    };
    let mut latest: std::collections::BTreeMap<String, (i64, String)> =
        std::collections::BTreeMap::new();
    let mut bad = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            bad += 1;
            continue;
        };
        let (Some(repo), Some(status), Some(time)) =
            (v["repo"].as_str(), v["status"].as_str(), v["time"].as_i64())
        else {
            bad += 1;
            continue;
        };
        let e = latest
            .entry(repo.to_string())
            .or_insert((i64::MIN, String::new()));
        if time >= e.0 {
            *e = (time, status.to_string());
        }
    }
    if latest.is_empty() {
        return "deps: report file has no readable rows — dependency CVE state UNKNOWN".to_string();
    }
    let viol = latest.values().filter(|(_, s)| s == "violation").count();
    let clean = latest
        .values()
        .filter(|(_, s)| matches!(s.as_str(), "clean" | "not_applicable"))
        .count();
    // Any status other than the known ones counts as undetermined.
    let und = latest.len() - viol - clean;
    let limit = stale_secs();
    let stale: Vec<&String> = latest
        .iter()
        .filter(|(_, (t, _))| ctx.now.saturating_sub(*t) > limit)
        .map(|(r, _)| r)
        .collect();
    let mut seg = format!("deps: {viol} violation / {und} undetermined / {clean} clean");
    if !stale.is_empty() {
        seg.push_str(&format!(
            " — STALE: {} repo(s) not scanned within {}h (e.g. {})",
            stale.len(),
            limit / 3600,
            stale[0]
        ));
    }
    if bad > 0 {
        seg.push_str(&format!(
            " — UNKNOWN: {bad} unreadable report row(s), counts may be incomplete"
        ));
    }
    seg
}
