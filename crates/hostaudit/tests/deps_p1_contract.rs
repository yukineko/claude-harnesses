//! P1 contract tests: drive the built binary against file:// fixtures.
//! Env seam is documented in `src/deps.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::TempDir;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";
const VULN_ID: &str = "RUSTSEC-2099-0001";
const VULN_CVE: &str = "CVE-2099-0001";

struct Env {
    _tmp: TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["repo", "home", "osv/vulns"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        Env { _tmp: tmp, root }
    }
    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }
    fn home(&self) -> PathBuf {
        self.root.join("home").join(".hostaudit")
    }
    fn osv_dir(&self) -> PathBuf {
        self.root.join("osv")
    }
    fn kev_file(&self) -> PathBuf {
        self.root.join("kev.json")
    }
    fn lock(&self, text: &str) {
        fs::write(self.repo().join("Cargo.lock"), text).unwrap();
    }
    fn osv_batch(&self, body: &str) {
        fs::write(self.osv_dir().join("querybatch.json"), body).unwrap();
    }
    fn osv_vuln(&self, id: &str, cve: &str) {
        let v = json!({"id": id, "aliases": [cve], "summary": "x", "affected": [],
                       "database_specific": {}, "severity": []});
        fs::write(
            self.osv_dir().join("vulns").join(format!("{id}.json")),
            v.to_string(),
        )
        .unwrap();
    }
    fn kev(&self, cves: &[&str]) {
        let vs: Vec<Value> = cves.iter().map(|c| json!({"cveID": c})).collect();
        fs::write(self.kev_file(), json!({"vulnerabilities": vs}).to_string()).unwrap();
    }
    fn write_cache(&self, name: &str, body: Value) {
        let d = self.home().join("cache");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(name), body.to_string()).unwrap();
    }
    /// Seed the KEV cache in hostaudit's canonical `feeds::cached` shape and
    /// location: `<state_dir>/kev-cache/kev.json` =
    /// `{"key":"kev","fetched_at":<secs>,"data":{"vulnerabilities":[<cve ids>]}}`.
    fn seed_kev_cache(&self, fetched_at: u64, cves: &[&str]) {
        let d = self.home().join("kev-cache");
        fs::create_dir_all(&d).unwrap();
        let body =
            json!({"key": "kev", "fetched_at": fetched_at, "data": {"vulnerabilities": cves}});
        fs::write(d.join("kev.json"), body.to_string()).unwrap();
    }
    /// Run `hostaudit deps scan <repo> --json`. `osv`/`kev` are the URL env values.
    fn scan(&self, osv: &Path, kev: &Path) -> (i32, Value, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_hostaudit"))
            .args(["deps", "scan", self.repo().to_str().unwrap(), "--json"])
            .env("HOME", self.root.join("home"))
            .env("HOSTAUDIT_OSV_API_URL", format!("file://{}", osv.display()))
            .env("HOSTAUDIT_KEV_URL", format!("file://{}", kev.display()))
            .env_remove("HOSTAUDIT_MAX_AGE_HOURS")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let json = serde_json::from_str(&stdout).unwrap_or(Value::Null);
        (out.status.code().unwrap_or(-1), json, stdout)
    }
    fn sent_names(&self) -> Vec<String> {
        let q: Value = serde_json::from_str(
            &fs::read_to_string(self.home().join("last-osv-query.json")).unwrap(),
        )
        .unwrap();
        q["queries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["package"]["name"].as_str().unwrap().to_string())
            .collect()
    }
}

fn pkg(name: &str, ver: &str, source: Option<&str>) -> String {
    let mut s = format!("[[package]]\nname = \"{name}\"\nversion = \"{ver}\"\n");
    if let Some(src) = source {
        s.push_str(&format!("source = \"{src}\"\n"));
    }
    s.push('\n');
    s
}

fn lock_of(pkgs: &[String]) -> String {
    format!("version = 3\n\n{}", pkgs.concat())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn finding<'a>(j: &'a Value, name: &str) -> &'a Value {
    j["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("no findings array in {j}"))
        .iter()
        .find(|f| f["package"] == name)
        .unwrap_or_else(|| panic!("no finding for {name} in {j}"))
}

fn vulnerable_env() -> Env {
    let e = Env::new();
    e.lock(&lock_of(&[pkg("badcrate", "1.0.0", Some(CRATES_IO))]));
    e.osv_batch(
        &json!({"results": [{"vulns": [{"id": VULN_ID, "modified": "2026-01-01T00:00:00Z"}]}]})
            .to_string(),
    );
    e.osv_vuln(VULN_ID, VULN_CVE);
    e
}

#[test]
fn a_vulnerable_package_is_violation_with_kev_yes() {
    let e = vulnerable_env();
    e.kev(&[VULN_CVE]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(j["status"], "violation", "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["status"], "violation");
    assert_eq!(f["kev"], "yes");
    assert_eq!(f["osv_ids"], json!([VULN_ID]));
}

#[test]
fn a_vulnerable_package_not_in_kev_is_kev_no() {
    let e = vulnerable_env();
    e.kev(&["CVE-2000-0000"]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["kev"], "no");
}

#[test]
fn b_kev_unavailable_without_cache_is_unknown_never_no() {
    let e = vulnerable_env();
    let missing = e.root.join("no-such-kev.json");
    let (code, j, raw) = e.scan(&e.osv_dir(), &missing);
    assert_eq!(code, 1, "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["kev"], "unknown", "{raw}");
    assert_eq!(f["status"], "violation", "{raw}");
}

#[test]
fn c_osv_unreachable_with_fresh_cache_uses_cache() {
    let e = vulnerable_env();
    e.kev(&[VULN_CVE]);
    e.write_cache(
        "osv.json",
        json!({"fetched_at": now(), "packages": {"badcrate@1.0.0": {"osv_ids": [VULN_ID], "cves": [VULN_CVE]}}}),
    );
    let missing = e.root.join("no-such-osv");
    let (code, j, raw) = e.scan(&missing, &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["status"], "violation", "{raw}");
    assert_eq!(f["osv_ids"], json!([VULN_ID]));
    assert_eq!(f["kev"], "yes");
}

#[test]
fn c_osv_unreachable_with_stale_cache_is_undetermined() {
    let e = vulnerable_env();
    e.kev(&[]);
    e.write_cache(
        "osv.json",
        json!({"fetched_at": 1, "packages": {"badcrate@1.0.0": {"osv_ids": [VULN_ID], "cves": [VULN_CVE]}}}),
    );
    let missing = e.root.join("no-such-osv");
    let (code, j, raw) = e.scan(&missing, &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["status"], "undetermined", "{raw}");
    assert_eq!(j["status"], "undetermined", "{raw}");
}

#[test]
fn c_osv_unreachable_without_cache_is_undetermined() {
    let e = vulnerable_env();
    e.kev(&[]);
    let missing = e.root.join("no-such-osv");
    let (code, j, raw) = e.scan(&missing, &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["status"], "undetermined", "{raw}");
}

#[test]
fn d_malformed_osv_json_is_undetermined_never_clean() {
    let e = vulnerable_env();
    e.kev(&[]);
    e.osv_batch("{ this is not json");
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["status"], "undetermined", "{raw}");
    assert_ne!(j["status"], "clean", "{raw}");
}

#[test]
fn d_osv_results_count_mismatch_is_undetermined() {
    let e = vulnerable_env();
    e.kev(&[]);
    e.osv_batch(r#"{"results": []}"#);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["status"], "undetermined", "{raw}");
}

#[test]
fn e_non_crates_io_packages_are_not_sent_and_are_undetermined() {
    let e = Env::new();
    e.lock(&lock_of(&[
        pkg("good", "1.0.0", Some(CRATES_IO)),
        pkg(
            "gitdep",
            "0.2.0",
            Some("git+https://example.com/x/gitdep?rev=abc#abc"),
        ),
        pkg("localdep", "0.3.0", None),
        pkg(
            "privdep",
            "0.4.0",
            Some("registry+https://private.example.com/index"),
        ),
    ]));
    e.osv_batch(r#"{"results": [{}]}"#);
    e.kev(&[]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(e.sent_names(), vec!["good".to_string()], "{raw}");
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "good")["status"], "clean", "{raw}");
    for n in ["gitdep", "localdep", "privdep"] {
        let f = finding(&j, n);
        assert_eq!(f["status"], "undetermined", "{n}: {raw}");
        assert!(
            f["reason"].as_str().unwrap_or("").contains("not queried"),
            "{n}: {raw}"
        );
    }
    assert_eq!(j["status"], "undetermined", "{raw}");
}

#[test]
fn f_no_cargo_lock_is_not_applicable_exit_0() {
    let e = Env::new();
    e.kev(&[]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 0, "{raw}");
    assert_eq!(j["status"], "not_applicable", "{raw}");
}

#[test]
fn g_unparsable_cargo_lock_is_undetermined_exit_1() {
    let e = Env::new();
    e.lock("[[package]\nname = = broken");
    e.kev(&[]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(j["status"], "undetermined", "{raw}");
}

#[test]
fn h_all_clean_exit_0() {
    let e = Env::new();
    e.lock(&lock_of(&[
        pkg("alpha", "1.0.0", Some(CRATES_IO)),
        pkg("beta", "2.0.0", Some("sparse+https://index.crates.io/")),
    ]));
    e.osv_batch(r#"{"results": [{}, {}]}"#);
    e.kev(&[]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 0, "{raw}");
    assert_eq!(j["status"], "clean", "{raw}");
    assert_eq!(finding(&j, "alpha")["status"], "clean");
    assert_eq!(finding(&j, "beta")["status"], "clean");
    assert_eq!(
        e.sent_names(),
        vec!["alpha".to_string(), "beta".to_string()]
    );
}

#[test]
fn i_usage_errors_exit_2() {
    for args in [vec![], vec!["bogus"], vec!["deps", "scan"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_hostaudit"))
            .args(&args)
            .env_remove("HOSTAUDIT_MAX_AGE_HOURS")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "args {args:?}");
    }
}

// ---- verifier follow-up (round 2) ----

/// Like `Env::scan` but with extra env vars (e.g. HOSTAUDIT_MAX_AGE_HOURS).
fn scan_with(e: &Env, osv: &Path, kev: &Path, extra: &[(&str, &str)]) -> (i32, Value, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hostaudit"));
    cmd.args(["deps", "scan", e.repo().to_str().unwrap(), "--json"])
        .env("HOME", e.root.join("home"))
        .env("HOSTAUDIT_OSV_API_URL", format!("file://{}", osv.display()))
        .env("HOSTAUDIT_KEV_URL", format!("file://{}", kev.display()))
        .env_remove("HOSTAUDIT_MAX_AGE_HOURS");
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let json = serde_json::from_str(&stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, stdout)
}

fn osv_cache_aged(e: &Env, age_secs: u64) {
    e.write_cache(
        "osv.json",
        json!({"fetched_at": now() - age_secs, "packages": {"badcrate@1.0.0": {"osv_ids": [VULN_ID], "cves": [VULN_CVE]}}}),
    );
}

#[test]
fn j_clean_package_with_kev_unavailable_is_clean_exit_0() {
    // CONTRACT DECISION: KEV is consulted only to classify a CVE that OSV
    // already reported. A package with no OSV vulns needs no KEV lookup, so
    // KEV being unavailable/uncached does not make it undetermined: clean,
    // exit 0. (The fail-closed side is covered by `k_*`: whenever a vuln
    // exists and KEV cannot be consulted, kev is "unknown" and named.)
    let e = Env::new();
    e.lock(&lock_of(&[pkg("alpha", "1.0.0", Some(CRATES_IO))]));
    e.osv_batch(r#"{"results": [{}]}"#);
    let missing = e.root.join("no-such-kev.json");
    let (code, j, raw) = e.scan(&e.osv_dir(), &missing);
    assert_eq!(code, 0, "{raw}");
    assert_eq!(j["status"], "clean", "{raw}");
    assert_eq!(finding(&j, "alpha")["status"], "clean", "{raw}");
}

#[test]
fn k_vulnerable_with_kev_unknown_is_not_clean_and_reason_names_kev() {
    let e = vulnerable_env();
    let missing = e.root.join("no-such-kev.json");
    let (code, j, raw) = e.scan(&e.osv_dir(), &missing);
    assert_eq!(code, 1, "{raw}");
    assert_ne!(j["status"], "clean", "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["kev"], "unknown", "{raw}");
    assert!(
        f["reason"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains("kev"),
        "reason must name KEV unknown: {raw}"
    );
}

#[test]
fn l_missing_vuln_detail_never_yields_kev_no() {
    // KEV contains the CVE; the details (aliases) cannot be read, so the
    // alias is unknowable. Exact contract: violation (the OSV id is known
    // from the batch), osv_ids kept, kev "unknown" (never "no").
    let e = Env::new();
    e.lock(&lock_of(&[pkg("badcrate", "1.0.0", Some(CRATES_IO))]));
    e.osv_batch(&json!({"results": [{"vulns": [{"id": VULN_ID, "modified": "x"}]}]}).to_string());
    e.kev(&[VULN_CVE]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["status"], "violation", "{raw}");
    assert_eq!(f["osv_ids"], json!([VULN_ID]), "{raw}");
    assert_eq!(f["kev"], "unknown", "{raw}");
}

#[test]
fn l_malformed_vuln_detail_never_yields_kev_no() {
    let e = Env::new();
    e.lock(&lock_of(&[pkg("badcrate", "1.0.0", Some(CRATES_IO))]));
    e.osv_batch(&json!({"results": [{"vulns": [{"id": VULN_ID, "modified": "x"}]}]}).to_string());
    fs::write(
        e.osv_dir().join("vulns").join(format!("{VULN_ID}.json")),
        "{ not json",
    )
    .unwrap();
    e.kev(&[VULN_CVE]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    let f = finding(&j, "badcrate");
    assert_eq!(f["status"], "violation", "{raw}");
    assert_eq!(f["osv_ids"], json!([VULN_ID]), "{raw}");
    assert_eq!(f["kev"], "unknown", "{raw}");
}

#[test]
fn m_kev_unreachable_with_fresh_cache_uses_cache() {
    let e = vulnerable_env();
    e.seed_kev_cache(now(), &[VULN_CVE]);
    let missing = e.root.join("no-such-kev.json");
    let (code, j, raw) = e.scan(&e.osv_dir(), &missing);
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["kev"], "yes", "{raw}");
}

#[test]
fn m_malformed_kev_without_cache_is_unknown() {
    let e = vulnerable_env();
    fs::write(e.kev_file(), "<<< not json").unwrap();
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["kev"], "unknown", "{raw}");
}

#[test]
fn n_query_body_has_ecosystem_and_exact_version() {
    let e = Env::new();
    e.lock(&lock_of(&[
        pkg("alpha", "1.2.3", Some(CRATES_IO)),
        pkg("beta", "0.9.0-rc.1", Some(CRATES_IO)),
    ]));
    e.osv_batch(r#"{"results": [{}, {}]}"#);
    e.kev(&[]);
    let _ = e.scan(&e.osv_dir(), &e.kev_file());
    let q: Value =
        serde_json::from_str(&fs::read_to_string(e.home().join("last-osv-query.json")).unwrap())
            .unwrap();
    let qs = q["queries"].as_array().unwrap();
    assert_eq!(qs.len(), 2, "{q}");
    assert_eq!(qs[0]["package"]["name"], "alpha");
    assert_eq!(qs[0]["version"], "1.2.3");
    assert_eq!(qs[1]["package"]["name"], "beta");
    assert_eq!(qs[1]["version"], "0.9.0-rc.1");
    for x in qs {
        assert_eq!(x["package"]["ecosystem"], "crates.io", "{q}");
    }
}

#[test]
fn o_no_cargo_lock_sends_no_query() {
    let e = Env::new();
    e.kev(&[]);
    let (code, _j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 0, "{raw}");
    assert!(
        !e.home().join("last-osv-query.json").exists(),
        "no Cargo.lock must not send any OSV query"
    );
}

#[test]
fn p_unknown_flag_is_usage_error() {
    let e = Env::new();
    let out = Command::new(env!("CARGO_BIN_EXE_hostaudit"))
        .args(["deps", "scan", e.repo().to_str().unwrap(), "--bogus"])
        .env_remove("HOSTAUDIT_MAX_AGE_HOURS")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn q_max_age_override_makes_two_hour_cache_stale() {
    let e = vulnerable_env();
    e.kev(&[]);
    osv_cache_aged(&e, 2 * 3600);
    let missing = e.root.join("no-such-osv");
    let (code, j, raw) = scan_with(
        &e,
        &missing,
        &e.kev_file(),
        &[("HOSTAUDIT_MAX_AGE_HOURS", "1")],
    );
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["status"], "undetermined", "{raw}");
}

#[test]
fn q_max_age_clamp_lower_bound_zero_means_one_hour() {
    // CLAMP 1..=168 hours: 0 clamps UP to 1 (never "no cache is fresh").
    // A 30-minute-old cache is therefore still usable with MAX_AGE_HOURS=0.
    let e = vulnerable_env();
    e.kev(&[]);
    osv_cache_aged(&e, 1800);
    let missing = e.root.join("no-such-osv");
    let (_c, j, raw) = scan_with(
        &e,
        &missing,
        &e.kev_file(),
        &[("HOSTAUDIT_MAX_AGE_HOURS", "0")],
    );
    assert_eq!(finding(&j, "badcrate")["status"], "violation", "{raw}");
}

#[test]
fn q_max_age_clamp_upper_bound_means_168_hours() {
    // 100000 clamps DOWN to 168: a 100h cache is usable, a 200h cache is not.
    let e = vulnerable_env();
    e.kev(&[]);
    let missing = e.root.join("no-such-osv");
    osv_cache_aged(&e, 100 * 3600);
    let (_c, j, raw) = scan_with(
        &e,
        &missing,
        &e.kev_file(),
        &[("HOSTAUDIT_MAX_AGE_HOURS", "100000")],
    );
    assert_eq!(finding(&j, "badcrate")["status"], "violation", "{raw}");
    osv_cache_aged(&e, 200 * 3600);
    let (_c, j, raw) = scan_with(
        &e,
        &missing,
        &e.kev_file(),
        &[("HOSTAUDIT_MAX_AGE_HOURS", "100000")],
    );
    assert_eq!(finding(&j, "badcrate")["status"], "undetermined", "{raw}");
}

// ---- verifier follow-up (round 3): fail-opens on empty sets ----

#[test]
fn r_empty_kev_feed_is_unknown_and_not_cached_as_usable() {
    // An empty KEV array is "feed gave us nothing usable", not "nothing is
    // exploited": kev must be unknown, never no.
    let e = vulnerable_env();
    e.kev(&[]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(finding(&j, "badcrate")["kev"], "unknown", "{raw}");
    // The empty set must not have been persisted as usable data: a follow-up
    // run with KEV unreachable must still be unknown (not served from cache).
    let missing = e.root.join("no-such-kev.json");
    let (code2, j2, raw2) = e.scan(&e.osv_dir(), &missing);
    assert_eq!(code2, 1, "{raw2}");
    assert_eq!(finding(&j2, "badcrate")["kev"], "unknown", "{raw2}");
}

#[test]
fn s_cargo_lock_with_zero_packages_is_undetermined() {
    let e = Env::new();
    e.lock("version = 3\n");
    e.kev(&[VULN_CVE]);
    let (code, j, raw) = e.scan(&e.osv_dir(), &e.kev_file());
    assert_eq!(code, 1, "{raw}");
    assert_eq!(j["status"], "undetermined", "{raw}");
}
