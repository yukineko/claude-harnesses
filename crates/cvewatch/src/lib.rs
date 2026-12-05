//! cvewatch P1 — scans a repo's `Cargo.lock` against OSV (crates.io packages
//! only) and CISA KEV with fail-closed feeds; implemented against
//! `tests/p1_contract.rs`. A failed/empty/unparsable feed or lockfile is never
//! clean. P2-P5 (other ecosystems, digest, propose, hostaudit sharing) are not
//! implemented.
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
//! * `CVEWATCH_MAX_AGE_HOURS` — cache max age (default 24, clamped to 1..=168:
//!   0 means 1, 100000 means 168; an unparsable value means 1, the restrictive
//!   side). A cache whose `fetched_at` is older than this (or absent/unreadable)
//!   is NOT usable.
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

use harness_core::verdict::{Required, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
///
/// Without `CVEWATCH_HOME`: `$HOME/.cvewatch`; with neither, a `cvewatch`
/// dir under the OS temp dir (the cache is only a fallback, so a transient
/// location can only make a scan *less* able to fall back, never cleaner).
pub fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("CVEWATCH_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    match std::env::var_os("HOME") {
        Some(h) if !h.is_empty() => PathBuf::from(h).join(".cvewatch"),
        _ => std::env::temp_dir().join("cvewatch"),
    }
}

/// Fetch a feed body: `file://` path or http(s) URL. Err = failed fetch.
///
/// For http(s) the curl exit status decides (`-f`: HTTP >= 400 is a failure);
/// stdout alone is never trusted.
pub fn fetch_text(url: &str) -> Result<String, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return match harness_core::boundary::read_to_string(Path::new(path)).require() {
            Required::Determined(Some(t)) => Ok(t),
            Required::Determined(None) => Err(format!("{path} does not exist")),
            Required::Blocked(why) => Err(why.to_string()),
        };
    }
    if is_http(url) {
        return curl(url, None);
    }
    Err(format!("unsupported feed URL {url:?}"))
}

fn is_http(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// GET (`body` = None) or POST JSON via curl; exit status decides.
fn curl(url: &str, body: Option<&str>) -> Result<String, String> {
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-fsSL", "--proto", "=https,http", "--max-time", "120"]);
    if body.is_some() {
        cmd.args([
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ]);
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }
    cmd.arg("--").arg(url);
    let stdin = body.map(|b| b.as_bytes().to_vec());
    match harness_core::boundary::run_with_timeout_and_stdin(
        &mut cmd,
        Duration::from_secs(150),
        stdin,
    )
    .require()
    {
        Required::Determined(o) => match o.stdout_on_success().require() {
            Required::Determined(s) => Ok(s),
            Required::Blocked(why) => Err(why.to_string()),
        },
        Required::Blocked(why) => Err(why.to_string()),
    }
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
const DEFAULT_KEV_URL: &str =
    "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json";

fn now_secs() -> Option<i64> {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(d.as_secs()).ok()
}

/// Cache max age in seconds: default 24h, clamped to 1..=168h.
fn max_age_secs() -> i64 {
    let hours = match std::env::var("CVEWATCH_MAX_AGE_HOURS") {
        Err(std::env::VarError::NotPresent) => 24,
        // Non-unicode: unreadable setting takes the restrictive floor.
        Err(std::env::VarError::NotUnicode(_)) => 1,
        // An unparsable value takes the restrictive floor (never a longer window).
        Ok(s) => s.trim().parse::<u64>().unwrap_or(1),
    };
    i64::try_from(hours.clamp(1, 168)).unwrap_or(1) * 3600
}

/// Read `cache/<name>` and return it iff it parses and is fresh enough.
fn read_cache(name: &str) -> Result<Value, String> {
    let path = home_dir().join("cache").join(name);
    let text = match harness_core::boundary::read_to_string(&path).require() {
        Required::Determined(Some(t)) => t,
        Required::Determined(None) => return Err("no cache".to_string()),
        Required::Blocked(why) => return Err(format!("cache unreadable: {why}")),
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("cache corrupt: {e}"))?;
    let fetched = v
        .get("fetched_at")
        .and_then(Value::as_i64)
        .ok_or("cache has no fetched_at")?;
    let now = now_secs().ok_or("clock unreadable")?;
    let age = now - fetched;
    if age < 0 || age > max_age_secs() {
        return Err(format!(
            "cache is {}h old (limit {}h)",
            age / 3600,
            max_age_secs() / 3600
        ));
    }
    Ok(v)
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let dir = path.parent().ok_or("path has no parent")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let text = serde_json::to_string(v).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Cache writes only feed the fallback path; a failure is surfaced on stderr
/// (the scan result itself is not affected by it).
fn write_cache(name: &str, body: Value) {
    let Some(now) = now_secs() else {
        eprintln!("cvewatch: warning: clock unreadable, cache {name} not written");
        return;
    };
    let mut body = body;
    body["fetched_at"] = Value::from(now);
    if let Err(e) = write_json(&home_dir().join("cache").join(name), &body) {
        eprintln!("cvewatch: warning: {e}");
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
        curl(&format!("{base}/v1/querybatch"), Some(body))?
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
        curl(&format!("{base}/v1/vulns/{id}"), None)?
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

fn from_cache(queried: &[&Package], why: &str) -> Vec<Osv> {
    let cache = match read_cache("osv.json") {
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

fn query_osv(queried: &[&Package]) -> Vec<Osv> {
    let base_raw = std::env::var("CVEWATCH_OSV_URL").unwrap_or_else(|_| DEFAULT_OSV_URL.into());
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
    if let Err(e) = write_json(&home_dir().join("last-osv-query.json"), &body) {
        eprintln!("cvewatch: warning: {e}");
    }
    let batch = match fetch_batch(base, &body.to_string(), queried.len()) {
        Ok(b) => b,
        Err(e) => return from_cache(queried, &e),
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
    write_cache("osv.json", serde_json::json!({ "packages": pk }));
    out
}

/// The KEV CVE set, from the feed or a fresh cache; Err = unknown.
fn load_kev() -> Result<HashSet<String>, String> {
    let url = std::env::var("CVEWATCH_KEV_URL").unwrap_or_else(|_| DEFAULT_KEV_URL.into());
    let fetched = fetch_text(&url)
        .and_then(|t| {
            let v: Value = serde_json::from_str(&t).map_err(|e| format!("KEV feed: {e}"))?;
            let arr = v
                .get("vulnerabilities")
                .and_then(Value::as_array)
                .ok_or("KEV feed: no `vulnerabilities` array")?;
            arr.iter()
                .map(|x| {
                    x.get("cveID")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| "KEV feed: entry without string cveID".to_string())
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .and_then(|cves| {
            // An empty KEV feed is not a real feed: "no CVE is exploited" must not be inferred.
            if cves.is_empty() {
                Err("KEV feed: empty vulnerabilities list".to_string())
            } else {
                Ok(cves)
            }
        });
    match fetched {
        Ok(cves) => {
            write_cache("kev.json", serde_json::json!({ "cves": cves }));
            Ok(cves.into_iter().collect())
        }
        Err(why) => {
            let c = read_cache("kev.json").map_err(|e| format!("{why}; {e}"))?;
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
pub fn scan(repo: &Path) -> Report {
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
        query_osv(&queried)
    };
    // KEV only classifies CVEs OSV reported: load it lazily.
    let any_vuln = osv
        .iter()
        .any(|o| matches!(o, Osv::Known { ids, .. } if !ids.is_empty()));
    let kev = if any_vuln { Some(load_kev()) } else { None };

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

fn usage() -> i32 {
    eprintln!("usage: cvewatch scan <repo> [--json]");
    2
}

/// CLI entry. Returns the process exit code (0 / 1 / 2).
pub fn run(args: &[String]) -> i32 {
    let Some((cmd, rest)) = args.split_first() else {
        return usage();
    };
    if cmd != "scan" {
        return usage();
    }
    let mut json = false;
    let mut repo: Option<&String> = None;
    for a in rest {
        if a == "--json" {
            json = true;
        } else if a.starts_with("--") || repo.is_some() {
            return usage();
        } else {
            repo = Some(a);
        }
    }
    let Some(repo) = repo else {
        return usage();
    };
    let report = scan(Path::new(repo));
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("cvewatch: cannot serialize report: {e}");
                return 1;
            }
        }
    } else {
        println!("{}: {:?}", report.repo, report.status);
        for f in &report.findings {
            println!(
                "  {} {} {:?} kev={:?} {}",
                f.package, f.version, f.status, f.kev, f.reason
            );
        }
    }
    verdict_of(&report).exit_code(1)
}
