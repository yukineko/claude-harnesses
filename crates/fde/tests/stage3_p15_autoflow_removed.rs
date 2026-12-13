//! Stage 3 piece 15 (docs/DESIGN-fde-stage3-flow-integration.md): the autoflow
//! plugin is removed; its behaviour lives in fde (P-condukt + delegation audit
//! in `fde stop-gate`, `fde prompt-submit`, `fde pre-compact`).
//!
//! D-5 keeps the NAMES `ViolationSource::Autoflow`, `AUTOFLOW_*` env names and
//! `~/.autoflow` paths (fde owns them now). Those live under crates/ and are
//! not scanned here; what is scanned is the plugin / workspace / script wiring.
//!
//! Scripts rule: every line under scripts/ that mentions "autoflow"
//! (case-insensitive) must contain an allowlisted needle for that file. The
//! allowlist is explicit (file, needle) pairs; it holds only intended names
//! and historical prose. Anything else (script that drives the autoflow
//! binary / crate, or checks files of crates/autoflow) must be deleted or
//! repointed at fde, so it fails here until done.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn read(p: &Path) -> String {
    let bytes = fs::read(p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()));
    String::from_utf8_lossy(&bytes).into_owned()
}

/// (file relative to repo root, needle). A line mentioning autoflow in that
/// file passes only if it contains the needle.
const ALLOWED: &[(&str, &str)] = &[
    // historical prose in backlog repro docstrings (no code path touches autoflow)
    (
        "scripts/test_backlog_826c29bf.py",
        "criterion 5 (the autoflow",
    ),
    (
        "scripts/test_backlog_826c29bf.py",
        "(crates/autoflow/src/main.rs \"RETIRED 2026-08-20\")",
    ),
    (
        "scripts/test_backlog_abba6f0d.py",
        "(autoflow/src/main.rs's condukt spawn",
    ),
    (
        "scripts/test_backlog_abba6f0d.py",
        "already gone; autoflow/src/backlog.rs's lexical",
    ),
    // docs/autoflow-verdict-audit.md is a kept historical doc; its grid test stays
    (
        "scripts/test_backlog_622e33ca.py",
        "docs/autoflow-verdict-audit.md",
    ),
    (
        "scripts/test_backlog_622e33ca.py",
        "test_autoflow_verdict_audit_tables_keep_their_grid",
    ),
    // provenance prose of the fde-owned verbatim copies
    (
        "scripts/projkey-store-classification.toml",
        "Verbatim copy of crates/autoflow/src/backlog.rs",
    ),
    (
        "scripts/projkey-store-classification.toml",
        "Verbatim copy of autoflow's condukt.rs",
    ),
];

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()));
    for ent in rd {
        let p = ent.expect("dirent").path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if name != "__pycache__" && name != "target" {
                walk(&p, out);
            }
        } else if !name.ends_with(".pyc") {
            out.push(p);
        }
    }
}

#[test]
fn autoflow_crate_directory_is_gone() {
    assert!(
        !repo().join("crates/autoflow").exists(),
        "crates/autoflow must be removed"
    );
}

#[test]
fn workspace_has_no_autoflow_member() {
    let toml = read(&repo().join("Cargo.toml"));
    assert!(
        !toml.to_lowercase().contains("autoflow"),
        "workspace Cargo.toml must not mention autoflow"
    );
    // members is the glob crates/*, so the directory check above is what
    // removes the member; the lockfile must agree once cargo re-resolves.
    let lock = read(&repo().join("Cargo.lock"));
    assert!(
        !lock.contains("name = \"autoflow\""),
        "Cargo.lock still has the autoflow package"
    );
}

#[test]
fn marketplace_has_no_autoflow_entry() {
    let v: serde_json::Value =
        serde_json::from_str(&read(&repo().join(".claude-plugin/marketplace.json")))
            .expect("marketplace.json parses");
    let plugins = v["plugins"].as_array().expect("plugins array");
    let bad: Vec<_> = plugins
        .iter()
        .filter(|p| p.to_string().to_lowercase().contains("autoflow"))
        .map(|p| p["name"].to_string())
        .collect();
    assert!(
        bad.is_empty(),
        "marketplace entries mentioning autoflow: {bad:?}"
    );
    assert!(
        plugins.iter().any(|p| p["name"] == "fde"),
        "fde entry must remain"
    );
}

#[test]
fn no_hooks_json_invokes_autoflow() {
    let mut hits = Vec::new();
    for ent in fs::read_dir(repo().join("crates")).expect("crates dir") {
        let hooks = ent.expect("dirent").path().join("hooks/hooks.json");
        if hooks.is_file() && read(&hooks).to_lowercase().contains("autoflow") {
            hits.push(hooks.display().to_string());
        }
    }
    assert!(
        hits.is_empty(),
        "hooks.json files invoking autoflow: {hits:?}"
    );
}

#[test]
fn scripts_reference_autoflow_only_through_the_allowlist() {
    let root = repo();
    let mut files = Vec::new();
    walk(&root.join("scripts"), &mut files);
    assert!(
        !files.is_empty(),
        "scripts/ unexpectedly empty (cannot determine)"
    );
    let mut offenders = Vec::new();
    for f in files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (i, line) in read(&f).lines().enumerate() {
            if !line.to_lowercase().contains("autoflow") {
                continue;
            }
            let ok = ALLOWED
                .iter()
                .any(|(file, needle)| *file == rel && line.contains(needle));
            if !ok {
                offenders.push(format!("{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "scripts still reference autoflow outside the allowlist:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn allowlist_has_no_stale_entries() {
    // An allowlist entry that matches no line any more would silently widen
    // nothing but rot; require each pair to still be live.
    let root = repo();
    for (file, needle) in ALLOWED {
        let text = read(&root.join(file));
        assert!(
            text.lines()
                .any(|l| l.to_lowercase().contains("autoflow") && l.contains(needle)),
            "stale allowlist entry {file}: {needle}"
        );
    }
}

#[test]
fn fde_owns_the_autoflow_hook_events() {
    let v: serde_json::Value =
        serde_json::from_str(&read(&repo().join("crates/fde/hooks/hooks.json")))
            .expect("fde hooks.json parses");
    for (event, sub) in [
        ("Stop", "bin/fde stop-gate"),
        ("UserPromptSubmit", "bin/fde prompt-submit"),
        ("PreCompact", "bin/fde pre-compact"),
    ] {
        let wired = v["hooks"][event].to_string();
        assert!(
            wired.contains(sub),
            "fde hooks.json must wire {event} -> `{sub}`, got {wired}"
        );
    }
}
