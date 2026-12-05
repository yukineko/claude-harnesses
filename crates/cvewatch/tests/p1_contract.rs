//! P1 contract tests: drive the built binary against file:// fixtures.
//! Env seam is documented in `src/lib.rs`.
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
        self.root.join("home")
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
    /// Run `cvewatch scan <repo> --json`. `osv`/`kev` are the URL env values.
    fn scan(&self, osv: &Path, kev: &Path) -> (i32, Value, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_cvewatch"))
            .args(["scan", self.repo().to_str().unwrap(), "--json"])
            .env("CVEWATCH_HOME", self.home())
            .env("CVEWATCH_OSV_URL", format!("file://{}", osv.display()))
            .env("CVEWATCH_KEV_URL", format!("file://{}", kev.display()))
            .env_remove("CVEWATCH_MAX_AGE_HOURS")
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
    for args in [vec![], vec!["bogus"], vec!["scan"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_cvewatch"))
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "args {args:?}");
    }
}
