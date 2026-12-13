#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R12): delivery items that are plain file facts.
//!
//! Proves: the new crate exists with Cargo.toml / plugin.json /
//! marketplace.json entry in lockstep (equal, semver >= 0.1.0); GLOSSARY has a memgate crate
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

/// Parse `x.y.z` (digits only) into a tuple; None if not plain semver.
fn semver(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.split('.');
    let t = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    it.next().is_none().then_some(t)
}

/// The lockstep judgment: the three versions agree with each other and are a
/// valid semver >= 0.1.0 (the first release; later micro bumps are required by
/// CLAUDE.md on every change to the crate, so the version is not pinned).
fn judge_lockstep(cargo: &str, plugin: &str, marketplace: &str) -> Result<(), String> {
    if cargo != plugin || plugin != marketplace {
        return Err(format!(
            "not in lockstep: Cargo.toml={cargo} plugin.json={plugin} marketplace.json={marketplace}"
        ));
    }
    match semver(cargo) {
        Some(v) if v >= (0, 1, 0) => Ok(()),
        _ => Err(format!("{cargo} is not a semver >= 0.1.0")),
    }
}

#[test]
fn lockstep_judgment_rejects_disagreement_and_bad_semver() {
    assert!(judge_lockstep("0.1.0", "0.1.0", "0.1.0").is_ok());
    assert!(judge_lockstep("0.1.7", "0.1.7", "0.1.7").is_ok());
    assert!(judge_lockstep("0.1.2", "0.1.1", "0.1.2").is_err());
    assert!(judge_lockstep("0.1.2", "0.1.2", "0.1.1").is_err());
    assert!(judge_lockstep("0.1.1", "0.1.2", "0.1.2").is_err());
    assert!(judge_lockstep("0.0.9", "0.0.9", "0.0.9").is_err());
    assert!(judge_lockstep("0.1", "0.1", "0.1").is_err());
    assert!(judge_lockstep("0.1.x", "0.1.x", "0.1.x").is_err());
}

#[test]
fn crate_is_in_lockstep() {
    let cargo = read("crates/memgate/Cargo.toml");
    let v: toml::Value = toml::from_str(&cargo).unwrap();
    assert_eq!(v["package"]["name"].as_str(), Some("memgate"));
    let cargo_v = v["package"]["version"].as_str().expect("Cargo.toml version");

    let plugin: serde_json::Value =
        serde_json::from_str(&read("crates/memgate/.claude-plugin/plugin.json")).unwrap();
    assert_eq!(plugin["name"], "memgate");
    let plugin_v = plugin["version"].as_str().expect("plugin.json version");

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
    let mk_v = entries[0]["version"].as_str().expect("marketplace version");
    if let Err(e) = judge_lockstep(cargo_v, plugin_v, mk_v) {
        panic!("{e}");
    }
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
