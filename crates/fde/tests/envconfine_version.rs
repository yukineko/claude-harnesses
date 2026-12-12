//! env-confine R6: fde version >= 0.1.129 (RED commit 0.1.128) and equal in
//! Cargo.toml, plugin.json, the marketplace.json fde entry and the Cargo.lock fde entry.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn cargo_version() -> String {
    let v: toml::Value = toml::from_str(&read("Cargo.toml")).expect("Cargo.toml parses");
    v["package"]["version"]
        .as_str()
        .expect("version string")
        .to_string()
}

fn plugin_version() -> String {
    let v: serde_json::Value =
        serde_json::from_str(&read(".claude-plugin/plugin.json")).expect("plugin.json parses");
    v["version"].as_str().expect("version string").to_string()
}

fn marketplace_version() -> String {
    let v: serde_json::Value = serde_json::from_str(&read("../../.claude-plugin/marketplace.json"))
        .expect("marketplace.json parses");
    let e = v["plugins"]
        .as_array()
        .expect("plugins array")
        .iter()
        .find(|p| p["name"] == "fde")
        .expect("fde entry in marketplace.json");
    e["version"].as_str().expect("version string").to_string()
}

fn lock_version() -> String {
    let v: toml::Value = toml::from_str(&read("../../Cargo.lock")).expect("Cargo.lock parses");
    let e = v["package"]
        .as_array()
        .expect("package array")
        .iter()
        .find(|p| p["name"].as_str() == Some("fde"))
        .expect("fde entry in Cargo.lock");
    e["version"].as_str().expect("version string").to_string()
}

fn parse(v: &str) -> Vec<u64> {
    v.split('.')
        .map(|c| {
            c.parse::<u64>()
                .unwrap_or_else(|_| panic!("non-numeric component in {v:?}"))
        })
        .collect()
}

#[test]
fn four_versions_are_equal() {
    let c = cargo_version();
    assert_eq!(c, plugin_version(), "Cargo.toml vs plugin.json");
    assert_eq!(c, marketplace_version(), "Cargo.toml vs marketplace.json");
    assert_eq!(c, lock_version(), "Cargo.toml vs Cargo.lock");
}

#[test]
fn version_is_at_least_0_1_129_numerically() {
    let v = parse(&cargo_version());
    assert!(
        v >= parse("0.1.129"),
        "version {v:?} must be >= 0.1.129 (RED commit 0.1.128)"
    );
}

#[test]
fn comparison_is_numeric_not_textual() {
    assert!(parse("0.1.1000") >= parse("0.1.129"));
    assert!(parse("0.1.99") < parse("0.1.129"));
}
