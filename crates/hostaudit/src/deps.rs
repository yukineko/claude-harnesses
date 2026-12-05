//! `hostaudit deps scan` (folded in from the former cvewatch P1, ruling
//! 2026-12-06) — scans a repo's `Cargo.lock` against OSV (crates.io packages
//! only) and CISA KEV with fail-closed feeds; driven by
//! `tests/deps_p1_contract.rs`. A failed/empty/unparsable feed or lockfile is
//! never clean. Fetching, cache freshness and KEV parsing are the shared
//! implementations in `feeds.rs`; this module only adds the OSV querybatch
//! flow and its cache layout. Other ecosystems, digest and propose are not
//! implemented.
//!
//! # Env seam (the contract the tests drive)
//!
//! * `HOME` — `~/.hostaudit` is the state/cache dir (hostaudit's state-dir
//!   seam, `Ctx::state_dir`). Files, all under it:
//!   * `cache/osv.json`: `{"fetched_at": <unix secs>, "packages": {"<name>@<version>":
//!     {"osv_ids": ["RUSTSEC-..."], "cves": ["CVE-..."]}}}`
//!   * `cache/kev.json`: `{"fetched_at": <unix secs>, "cves": ["CVE-..."]}`
//!   * `last-osv-query.json`: the exact JSON body of the last querybatch request
//!     (written on every scan that queries OSV, even if the fetch then fails).
//! * `HOSTAUDIT_OSV_API_URL` — OSV API base URL (distinct from
//!   `HOSTAUDIT_OSV_URL`, the ecosystem-dump feed). `https://...` is fetched
//!   over the network; `file://<dir>` reads `<dir>/querybatch.json` (batch
//!   response) and `<dir>/vulns/<id>.json` (details). A missing/unreadable/
//!   malformed file is a failed fetch.
//! * `HOSTAUDIT_KEV_URL` — KEV feed URL (shared with the other subcommands);
//!   `file://<path>` reads that JSON file.
//! * `HOSTAUDIT_MAX_AGE_HOURS` — cache max age for every feed (default 24,
//!   clamped to 1..=168: 0 means 1, 100000 means 168; an unparsable value means
//!   1, the restrictive side; parsed in `config.rs`). A cache whose
//!   `fetched_at` is older than this (or absent/unreadable/in the future) is
//!   NOT usable.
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
//! `hostaudit deps scan <repo> [--json]`: exit 0 = clean or not_applicable; 1 =
//! violation or undetermined; 2 = usage error (clap).

use crate::config::Ctx;
use crate::feeds::{fetch_text, is_http, kev_ids, post_json, read_stamped, write_json_atomic};
use crate::finding::{print_err, print_out};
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

const CRATES_IO_GIT_INDEX: &str = "registry+https://github.com/rust-lang/crates.io-index";
const CRATES_IO_SPARSE: &str = "sparse+https://index.crates.io/";

fn classify_source(source: Option<&str>) -> Source {
    match source {
        None => Source::Path,
        Some(s) if s == CRATES_IO_GIT_INDEX || s == CRATES_IO_SPARSE => Source::CratesIo,
        Some(s) if s.starts_with("git+") => Source::Git,
        Some(_) => Source::OtherRegistry,
    }
}

/// Parse a Cargo.lock. Err = unparsable (caller reports `undetermined`).
pub fn parse_cargo_lock(text: &str) -> Result<Vec<Package>, String> {
    let v: toml::Value = toml::from_str(text).map_err(|e| format!("Cargo.lock: {e}"))?;
    let table = v.as_table().ok_or("Cargo.lock: not a table")?;
    if !table.contains_key("package") && !table.contains_key("version") {
        return Err("Cargo.lock: neither `package` nor `version` key (not a lockfile)".into());
    }
    // An empty package set would read downstream as "nothing to check = pass".
    let Some(pkgs) = table.get("package") else {
        return Err("Cargo.lock: no [[package]] entries (empty set is undetermined)".into());
    };
    let arr = pkgs
        .as_array()
        .ok_or("Cargo.lock: `package` is not an array")?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, p) in arr.iter().enumerate() {
        let name = p
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("Cargo.lock: package #{i} has no string `name`"))?;
        let version = p
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("Cargo.lock: package {name} has no string `version`"))?;
        let source =
            match p.get("source") {
                None => None,
                Some(s) => Some(s.as_str().ok_or_else(|| {
                    format!("Cargo.lock: package {name} has a non-string `source`")
                })?),
            };
        out.push(Package {
            name: name.to_string(),
            version: version.to_string(),
            source: classify_source(source),
        });
    }
    Ok(out)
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

fn pkg_key(p: &Package) -> String {
    format!("{}@{}", p.name, p.version)
}

fn from_cache(ctx: &Ctx, queried: &[&Package], why: &str) -> Vec<Osv> {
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

fn query_osv(ctx: &Ctx, queried: &[&Package]) -> Vec<Osv> {
    let base_raw =
        std::env::var("HOSTAUDIT_OSV_API_URL").unwrap_or_else(|_| DEFAULT_OSV_URL.into());
    let base = base_raw.trim_end_matches('/');
    let queries: Vec<Value> = queried
        .iter()
        .map(|p| {
            serde_json::json!({
                "package": {"name": p.name, "ecosystem": "crates.io"},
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

/// The KEV CVE set, from the feed or a fresh cache; Err = unknown.
fn load_kev(ctx: &Ctx) -> Result<HashSet<String>, String> {
    // Fetch + shape check are the shared `feeds` ones (empty/missing list = Err).
    let fetched = fetch_text(&ctx.kev_url).and_then(|t| {
        let v: Value = serde_json::from_str(&t).map_err(|e| format!("KEV feed: not JSON: {e}"))?;
        kev_ids(&v)
    });
    match fetched {
        Ok(cves) => {
            write_cache(ctx, "kev.json", serde_json::json!({ "cves": cves }));
            Ok(cves.into_iter().collect())
        }
        Err(why) => {
            let c = read_cache(ctx, "kev.json").map_err(|e| format!("{why}; {e}"))?;
            let arr = c
                .get("cves")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{why}; KEV cache has no cves array"))?;
            let set = arr
                .iter()
                .map(|x| x.as_str().map(str::to_string))
                .collect::<Option<HashSet<_>>>()
                .ok_or_else(|| format!("{why}; KEV cache has a non-string cve"))?;
            if set.is_empty() {
                return Err(format!("{why}; KEV cache is empty"));
            }
            Ok(set)
        }
    }
}

// ----------------------------------------------------------------- scan

fn finding(p: &Package, status: Status, kev: Kev, ids: Vec<String>, reason: String) -> Finding {
    Finding {
        package: p.name.clone(),
        version: p.version.clone(),
        status,
        osv_ids: ids,
        kev,
        reason,
    }
}

fn overall(findings: &[Finding]) -> Status {
    if findings.iter().any(|f| f.status == Status::Violation) {
        Status::Violation
    } else if findings.iter().any(|f| f.status == Status::Undetermined) {
        Status::Undetermined
    } else {
        Status::Clean
    }
}

fn undetermined_report(repo: &Path, reason: String) -> Report {
    Report {
        repo: repo.display().to_string(),
        status: Status::Undetermined,
        findings: vec![Finding {
            package: "Cargo.lock".into(),
            version: String::new(),
            status: Status::Undetermined,
            osv_ids: Vec::new(),
            kev: Kev::Unknown,
            reason,
        }],
    }
}

/// Scan a repo directory (see the module docs for semantics).
pub fn scan(ctx: &Ctx, repo: &Path) -> Report {
    let lock = repo.join("Cargo.lock");
    let text = match harness_core::boundary::read_to_string(&lock).require() {
        Required::Determined(Some(t)) => t,
        Required::Determined(None) => {
            return Report {
                repo: repo.display().to_string(),
                status: Status::NotApplicable,
                findings: Vec::new(),
            }
        }
        Required::Blocked(why) => {
            return undetermined_report(repo, format!("Cargo.lock unreadable: {why}"))
        }
    };
    let pkgs = match parse_cargo_lock(&text) {
        Ok(p) => p,
        Err(e) => return undetermined_report(repo, e),
    };
    let queried: Vec<&Package> = pkgs
        .iter()
        .filter(|p| p.source == Source::CratesIo)
        .collect();
    let mut osv: Vec<Osv> = if queried.is_empty() {
        Vec::new()
    } else {
        query_osv(ctx, &queried)
    };
    // KEV only classifies CVEs OSV reported: load it lazily.
    let any_vuln = osv
        .iter()
        .any(|o| matches!(o, Osv::Known { ids, .. } if !ids.is_empty()));
    let kev = if any_vuln { Some(load_kev(ctx)) } else { None };

    osv.reverse();
    let mut findings = Vec::with_capacity(pkgs.len());
    for p in &pkgs {
        if p.source != Source::CratesIo {
            let what = match p.source {
                Source::Git => "git source",
                Source::Path => "path/workspace package (no registry source)",
                _ => "non-crates.io registry",
            };
            findings.push(finding(
                p,
                Status::Undetermined,
                Kev::Unknown,
                Vec::new(),
                format!("not queried: {what}; only crates.io packages are sent to OSV"),
            ));
            continue;
        }
        let Some(o) = osv.pop() else {
            findings.push(finding(
                p,
                Status::Undetermined,
                Kev::Unknown,
                Vec::new(),
                "internal: no OSV result for queried package".into(),
            ));
            continue;
        };
        findings.push(match o {
            Osv::Unknown(r) => finding(p, Status::Undetermined, Kev::Unknown, Vec::new(), r),
            Osv::Known { ids, .. } if ids.is_empty() => finding(
                p,
                Status::Clean,
                Kev::No,
                ids,
                "no known vulnerabilities in OSV".into(),
            ),
            Osv::Known { ids, cves } => {
                let (k, note) = match (&cves, &kev) {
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
                finding(p, Status::Violation, k, ids, reason)
            }
        });
    }
    Report {
        repo: repo.display().to_string(),
        status: overall(&findings),
        findings,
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
