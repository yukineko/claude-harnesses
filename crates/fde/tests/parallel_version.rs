//! R5 (fde-parallel): the three version strings are equal and strictly greater than 0.1.114.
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
        .expect("[package].version is a string")
        .to_string()
}

fn plugin_version() -> String {
    let v: serde_json::Value =
        serde_json::from_str(&read(".claude-plugin/plugin.json")).expect("plugin.json parses");
    v["version"]
        .as_str()
        .expect("version is a string")
        .to_string()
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
    e["version"]
        .as_str()
        .expect("version is a string")
        .to_string()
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
fn three_versions_are_equal() {
    let (c, p, m) = (cargo_version(), plugin_version(), marketplace_version());
    assert_eq!(c, p, "Cargo.toml vs plugin.json");
    assert_eq!(c, m, "Cargo.toml vs marketplace.json");
}

#[test]
fn version_is_strictly_greater_than_0_1_114_numerically() {
    let v = parse(&cargo_version());
    assert!(
        v > parse("0.1.114"),
        "version {v:?} must be strictly greater than 0.1.114 (numeric per component)"
    );
}

#[test]
fn comparison_is_numeric_not_textual() {
    // 0.1.1000 > 0.1.114 numerically although "0.1.1000" < "0.1.114" as text.
    assert!(parse("0.1.1000") > parse("0.1.114"));
    assert!(parse("0.1.99") < parse("0.1.114"));
}
