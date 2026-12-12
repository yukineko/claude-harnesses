#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R12): delivery items that are plain file facts.
//!
//! Proves: the new crate exists with Cargo.toml / plugin.json /
//! marketplace.json entry in lockstep at 0.1.0; GLOSSARY has a memgate crate
//! row; memgate is NOT registered in the GATE_CRATES sources (v1 decision,
//! mirrors modelguard) while the canonical line itself still exists.
//!
//! DOES NOT PROVE: rollout having been run, the live-session canary
//! observation, the A4 observation of real Claude Code rewriting a memory
//! file, the backlog ids for the follow-up items, or that
//! `check-plugin-versions.py` exits 0 (run that script separately).

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn crate_is_in_lockstep_at_0_1_0() {
    let cargo = read("crates/memgate/Cargo.toml");
    let v: toml::Value = toml::from_str(&cargo).unwrap();
    assert_eq!(v["package"]["name"].as_str(), Some("memgate"));
    assert_eq!(
        v["package"]["version"].as_str(),
        Some("0.1.0"),
        "Cargo.toml"
    );

    let plugin: serde_json::Value =
        serde_json::from_str(&read("crates/memgate/.claude-plugin/plugin.json")).unwrap();
    assert_eq!(plugin["name"], "memgate");
    assert_eq!(plugin["version"], "0.1.0", "plugin.json");

    let mk: serde_json::Value =
        serde_json::from_str(&read(".claude-plugin/marketplace.json")).unwrap();
    let entries: Vec<&serde_json::Value> = mk["plugins"]
        .as_array()
        .expect("plugins array")
        .iter()
        .filter(|p| p["name"] == "memgate")
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "exactly one marketplace entry for memgate"
    );
    assert_eq!(entries[0]["version"], "0.1.0", "marketplace.json");
}

#[test]
fn glossary_has_a_memgate_crate_row() {
    let g = read("docs/GLOSSARY.md");
    let rows: Vec<&str> = g.lines().filter(|l| l.starts_with("| memgate |")).collect();
    assert_eq!(rows.len(), 1, "exactly one `| memgate |` crate-table row");
}

#[test]
fn memgate_is_not_registered_in_gate_crates_in_v1() {
    let sh = read("scripts/rollout-plugins.sh");
    let line = sh
        .lines()
        .find(|l| l.starts_with("GATE_CRATES="))
        .expect("canonical GATE_CRATES= line exists");
    assert!(line.contains("blastguard"), "sanity: {line}");
    assert!(
        !line.contains("memgate"),
        "v1 must not register memgate: {line}"
    );
    let fleet = read("crates/harness-core/src/fleet.rs");
    let at = fleet
        .find("pub const GATE_CRATES: &[&str] =")
        .expect("fleet GATE_CRATES");
    let decl: String = fleet[at..].lines().take(20).collect::<Vec<_>>().join("\n");
    assert!(decl.contains("blastguard"), "sanity");
    assert!(!decl.contains("memgate"), "{decl}");
    assert!(
        root().join("crates/memgate").is_dir(),
        "the memgate crate directory must exist (otherwise the absence above proves nothing)"
    );
}
