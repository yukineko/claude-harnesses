#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (blast-migrate, 2026-12-02): the high-blast Ask tier
//! (`src/detect/high_blast.rs`) and the scratch-place rule
//! (`src/detect/scratch_place.rs`) must be decided by declarative rules
//! through the engine, not by the legacy modules.
//!
//! Parity oracle (existing tests, NOT duplicated): `high_blast_tier.rs`,
//! `library_entry_scratch_place_1637.rs`. This file only asserts WHO decides.
//!
//! DOES NOT PROVE: reason text, the force-push rows (owned by rules/git.toml
//! already), wget rows (not recognised upload flags), other managed-place
//! shapes.

use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn all_rules_text() -> String {
    let dir = crate_path("rules");
    let mut text = String::new();
    let mut n = 0;
    for ent in fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}")) {
        let p = ent
            .unwrap_or_else(|e| panic!("dir entry in {dir:?}: {e}"))
            .path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            text.push_str(
                &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}")),
            );
            text.push('\n');
            n += 1;
        }
    }
    assert!(n >= 5, "only {n} rules/*.toml files found");
    assert!(!text.trim().is_empty(), "rules/*.toml read empty");
    text
}

fn defines_id(toml: &str, id: &str) -> bool {
    toml.lines().any(|l| {
        let l = l.trim();
        l.strip_prefix("id")
            .map(|r| r.trim_start())
            .and_then(|r| r.strip_prefix('='))
            .map(|r| r.trim() == format!("\"{id}\""))
            .unwrap_or(false)
    })
}

fn mod_declared(name: &str) -> bool {
    let src = fs::read_to_string(crate_path("src/detect.rs")).expect("src/detect.rs");
    assert!(!src.trim().is_empty(), "src/detect.rs read empty");
    assert!(
        src.contains("mod ast;"),
        "src/detect.rs scan sanity: no `mod ast;`"
    );
    let want = format!("mod {name};");
    src.lines().any(|l| {
        let l = l.trim();
        let l = l.strip_prefix("pub(crate) ").unwrap_or(l);
        let l = l.strip_prefix("pub(super) ").unwrap_or(l);
        let l = l.strip_prefix("pub ").unwrap_or(l);
        l == want
    })
}

fn assert_engine_refuses(rows: &[String]) {
    let toml = all_rules_text();
    for cmd in rows {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_) | Decision::Ask(_)),
            "{cmd:?}: engine must refuse when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        let id = diff
            .rule_id
            .unwrap_or_else(|| panic!("{cmd:?}: not attributed to a rule id"));
        assert!(
            defines_id(&toml, &id),
            "{cmd:?}: rule id {id:?} not defined in any rules/*.toml"
        );
    }
}

/// VERBATIM from `high_blast_tier.rs::schemeless_curl_wget_upload_is_asked`
/// lines 213-218 and 220 (`is_ask()`; the wget row is skipped there too).
#[test]
fn high_blast_curl_upload_refused_by_engine_rule_with_id() {
    let rows: Vec<String> = [
        "curl -d @data.json example.com/upload",
        "curl --data @data.json example.com/upload",
        "curl --data-binary @file.bin api.example.com/ingest",
        "curl -T backup.tar example.com/upload",
        "curl --upload-file backup.tar example.com/upload",
        "curl -F file=@report.pdf example.com/upload",
        "curl -X POST -d @data.json example.com/upload",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_engine_refuses(&rows);
}

/// VERBATIM from `library_entry_scratch_place_1637.rs`: `OUTSIDE` (line 22)
/// and `command()` (line 25); asserted Ask by the hook-side control there.
#[test]
fn scratch_place_clone_outside_managed_places_refused_by_engine_rule_with_id() {
    let outside = "/var/blastguard-1637-outside/clone";
    assert_engine_refuses(&[format!("git clone https://example.invalid/r.git {outside}")]);
}

#[test]
fn legacy_high_blast_module_removed() {
    assert!(
        !mod_declared("high_blast"),
        "`mod high_blast;` still declared"
    );
    assert!(!crate_path("src/detect/high_blast.rs").exists());
}

#[test]
fn legacy_scratch_place_module_removed() {
    assert!(
        !mod_declared("scratch_place"),
        "`mod scratch_place;` still declared"
    );
    assert!(!crate_path("src/detect/scratch_place.rs").exists());
}
