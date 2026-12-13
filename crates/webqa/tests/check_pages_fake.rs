#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `webqa check pages` against the REAL bundled `assets/check-pages.mjs` and
//! real `node`, with a fake `playwright` module (tests/fixtures/fake_modules).
//! Ported from sitecraft's `check_pages_origin.rs` and `check_pages_app_subdir.rs`
//! controls (PLAN invariant 7).
//!
//! Adaptation: sitecraft read a configured `pages` list and `--base-url`; webqa
//! takes `<url>` (one running origin, `/` is visited) or a directory it serves
//! itself on an ephemeral port. The fake scenario is keyed by exact URL, so these
//! use the `<url>` form (the fake never connects) with node's cwd being the
//! directory the test sets as the process cwd (where `playwright` is resolved).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const BASE: &str = "http://127.0.0.1:5173";

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn node_available() {
    let ok = Command::new("node")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    assert!(
        ok,
        "`node` is not runnable; these tests need real node to exercise check-pages.mjs"
    );
}

/// Install the fake playwright as `<pkg>/node_modules/playwright`.
fn install_fake_playwright(pkg: &Path) {
    let dst = pkg.join("node_modules").join("playwright");
    fs::create_dir_all(&dst).unwrap();
    fs::copy(
        manifest_dir().join("tests/fixtures/fake_modules/playwright/index.js"),
        dst.join("index.js"),
    )
    .unwrap();
}

struct Out {
    code: Option<i32>,
    stderr: String,
}

fn page(status: u16) -> serde_json::Value {
    serde_json::json!({ "status": status, "events": [], "links": [] })
}

/// Run `webqa check pages BASE` with cwd `cwd`; `playwright_at` (if any) is
/// where the fake module is installed; `NODE_PATH` is removed so only that
/// location can resolve it.
fn run(
    cwd: &Path,
    scratch: &Path,
    playwright_at: Option<&Path>,
    scenario: &serde_json::Value,
) -> Out {
    node_available();
    if let Some(p) = playwright_at {
        install_fake_playwright(p);
    }
    let scenario_path = scratch.join("scenario.json");
    fs::write(&scenario_path, scenario.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_webqa"))
        .arg("check")
        .arg("pages")
        .arg(BASE)
        .current_dir(cwd)
        .env("WEBQA_NODE", "node")
        .env("WEBQA_STATE_DIR", scratch.join("state"))
        .env("CLAUDE_PLUGIN_ROOT", manifest_dir())
        .env_remove("NODE_PATH")
        .env_remove("NODE_OPTIONS")
        .env("FAKE_PLAYWRIGHT_SCENARIO", &scenario_path)
        .env("FAKE_PLAYWRIGHT_LOG", scratch.join("calls.jsonl"))
        .output()
        .unwrap();
    Out {
        code: out.status.code(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    (dir, root)
}

#[test]
fn control_same_origin_pages_are_clean_through_real_script() {
    let (dir, root) = project();
    let scenario = serde_json::json!({ "pages": { format!("{BASE}/"): page(200) } });
    let out = run(&root, dir.path(), Some(&root), &scenario);
    assert_eq!(out.code, Some(0), "stderr: {}", out.stderr);
}

#[test]
fn control_same_origin_503_document_is_a_violation() {
    let (dir, root) = project();
    let scenario = serde_json::json!({ "pages": { format!("{BASE}/"): page(503) } });
    let out = run(&root, dir.path(), Some(&root), &scenario);
    assert_eq!(out.code, Some(1), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("asset-http-error"),
        "stderr: {}",
        out.stderr
    );
}

#[test]
fn control_playwright_nowhere_still_not_installed() {
    let (dir, root) = project();
    let scenario = serde_json::json!({ "pages": { format!("{BASE}/"): page(200) } });
    let out = run(&root, dir.path(), None, &scenario);
    assert_eq!(out.code, Some(2), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("playwright is not installed"),
        "stderr: {}",
        out.stderr
    );
}

#[test]
fn control_playwright_in_root_is_clean() {
    let (dir, root) = project();
    let scenario = serde_json::json!({ "pages": { format!("{BASE}/"): page(200) } });
    let out = run(&root, dir.path(), Some(&root), &scenario);
    assert_eq!(out.code, Some(0), "stderr: {}", out.stderr);
}
