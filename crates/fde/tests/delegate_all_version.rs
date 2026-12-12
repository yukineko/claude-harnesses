//! R12 (fde-delegate-all): lockstep version bump. fde must rise above its RED-commit base 0.1.134;
//! interventions must rise above its RED-commit base 0.1.1; each crate's three version sources agree.

// Whole-file integration test: unwrap/expect/panic are intentional asserts here
// (the workspace deny targets production code), same as the neighbouring fde tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    let p = root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn parse(v: &str) -> (u64, u64, u64) {
    let p: Vec<u64> = v
        .split('.')
        .map(|x| x.parse().unwrap_or_else(|_| panic!("bad version {v}")))
        .collect();
    assert_eq!(p.len(), 3, "bad version {v}");
    (p[0], p[1], p[2])
}

fn cargo_version(krate: &str) -> String {
    let t = read(&format!("crates/{krate}/Cargo.toml"));
    let mut in_pkg = false;
    for l in t.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_pkg = l == "[package]";
        } else if in_pkg && l.starts_with("version") {
            return l.split('"').nth(1).expect("quoted version").to_string();
        }
    }
    panic!("no [package].version in {krate}");
}

fn plugin_version(krate: &str) -> String {
    let v: serde_json::Value =
        serde_json::from_str(&read(&format!("crates/{krate}/.claude-plugin/plugin.json")))
            .expect("plugin.json json");
    v["version"]
        .as_str()
        .expect("plugin.json version")
        .to_string()
}

fn marketplace_version(krate: &str) -> String {
    let v: serde_json::Value =
        serde_json::from_str(&read(".claude-plugin/marketplace.json")).expect("marketplace json");
    let plugins = v["plugins"].as_array().expect("plugins array");
    let e = plugins
        .iter()
        .find(|p| p["name"].as_str() == Some(krate))
        .unwrap_or_else(|| panic!("marketplace entry {krate} missing"));
    e["version"].as_str().expect("entry version").to_string()
}

fn check(krate: &str, base: &str) {
    let c = cargo_version(krate);
    assert!(
        parse(&c) > parse(base),
        "{krate} Cargo.toml version {c} must be above base {base}"
    );
    assert_eq!(c, plugin_version(krate), "{krate}: Cargo vs plugin.json");
    assert_eq!(
        c,
        marketplace_version(krate),
        "{krate}: Cargo vs marketplace.json"
    );
}

#[test]
fn fde_version_above_base_and_lockstep() {
    check("fde", "0.1.134");
}

#[test]
fn interventions_version_above_base_and_lockstep() {
    check("interventions", "0.1.1");
}
