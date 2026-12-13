#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `webqa check pages` against the REAL bundled `assets/check-pages.mjs` and
//! real `node`, with a fake `playwright` module (tests/fixtures/fake_modules).
//! Ported from sitecraft's `check_pages_origin.rs` and `check_pages_app_subdir.rs`
//! (PLAN invariant 7), at the original strength: multi-page sites, the `/x` 503
//! case, and the off-origin pages-entry guard of the bundled script.
//!
//! Adaptation: sitecraft read a configured `pages` list and `--base-url`; webqa
//! takes a directory that it serves itself on an ephemeral loopback port (the
//! page list is every `*.html` under it, `index.html` -> `/`, `x.html` ->
//! `/x.html`) or `<url>`. The fake playwright matches a scenario entry by exact
//! URL, or, for loopback hosts only, by path (a key starting with `/`), so the
//! tests run in dir mode without knowing the port. node's cwd in dir mode is the
//! served directory; `playwright` resolves from its `node_modules` or an
//! ancestor's.
//!
//! The off-origin entry cannot be produced by the CLI (webqa builds the page list
//! itself, always as local paths), so those tests drive the bundled script
//! directly with the `{"base_url","pages"}` input it is contracted to accept.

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
    stdout: String,
    stderr: String,
    /// The fake's call log (one JSON line per call).
    calls: String,
}

fn page(status: u16) -> serde_json::Value {
    serde_json::json!({ "status": status, "events": [], "links": [] })
}

#[derive(Clone, Copy)]
enum Where {
    /// installed in the project root, which is an ancestor of the site dir
    Root,
    /// installed in the site dir itself (the app package)
    Site,
    Nowhere,
}

struct Project {
    _dir: tempfile::TempDir,
    scratch: PathBuf,
    root: PathBuf,
    site: PathBuf,
}

/// `<root>/` holds the project; the served site is `<root>/<site_rel>` ("" = root)
/// containing one empty-ish html file per entry of `html`.
fn project(site_rel: &str, html: &[&str]) -> Project {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().to_path_buf();
    let root = dir.path().join("proj");
    let site = if site_rel.is_empty() {
        root.clone()
    } else {
        root.join(site_rel)
    };
    fs::create_dir_all(&site).unwrap();
    for rel in html {
        fs::write(
            site.join(rel),
            "<!doctype html><html><body>page</body></html>",
        )
        .unwrap();
    }
    Project {
        _dir: dir,
        scratch,
        root,
        site,
    }
}

fn read_calls(scratch: &Path) -> String {
    fs::read_to_string(scratch.join("calls.jsonl")).unwrap_or_default()
}

fn write_scenario(p: &Project, scenario: &serde_json::Value) -> PathBuf {
    let path = p.scratch.join("scenario.json");
    fs::write(&path, scenario.to_string()).unwrap();
    path
}

fn install(p: &Project, at: Where) {
    match at {
        Where::Root => install_fake_playwright(&p.root),
        Where::Site => install_fake_playwright(&p.site),
        Where::Nowhere => {}
    }
}

/// `webqa check pages <site dir>`, process cwd = project root; `NODE_PATH` is
/// removed so only node_modules resolution can find the fake.
fn run_dir(p: &Project, at: Where, scenario: &serde_json::Value) -> Out {
    node_available();
    install(p, at);
    let scenario_path = write_scenario(p, scenario);
    let out = Command::new(env!("CARGO_BIN_EXE_webqa"))
        .arg("check")
        .arg("pages")
        .arg(&p.site)
        .current_dir(&p.root)
        .env("WEBQA_NODE", "node")
        .env("WEBQA_STATE_DIR", p.scratch.join("state"))
        .env("CLAUDE_PLUGIN_ROOT", manifest_dir())
        .env_remove("NODE_PATH")
        .env_remove("NODE_OPTIONS")
        .env("FAKE_PLAYWRIGHT_SCENARIO", &scenario_path)
        .env("FAKE_PLAYWRIGHT_LOG", p.scratch.join("calls.jsonl"))
        .output()
        .unwrap();
    Out {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        calls: read_calls(&p.scratch),
    }
}

/// The bundled script itself, with an explicit input (what Rust would send).
fn run_script(p: &Project, input: &serde_json::Value, scenario: &serde_json::Value) -> Out {
    node_available();
    install(p, Where::Root);
    let scenario_path = write_scenario(p, scenario);
    let out = Command::new("node")
        .arg(manifest_dir().join("assets/check-pages.mjs"))
        .arg(input.to_string())
        .current_dir(&p.root)
        .env_remove("NODE_PATH")
        .env_remove("NODE_OPTIONS")
        .env("FAKE_PLAYWRIGHT_SCENARIO", &scenario_path)
        .env("FAKE_PLAYWRIGHT_LOG", p.scratch.join("calls.jsonl"))
        .output()
        .unwrap();
    Out {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        calls: read_calls(&p.scratch),
    }
}

// ----------------------------------------------------------- off-origin ----

/// The script must answer `error` (exit 2, status "error") for a pages entry
/// that leaves the configured origin; exit 0 / status "ok" is the fail-open the
/// guard exists to prevent (the entry would be checked with every failure
/// filtered out as cross-origin). The answer must be about that entry, not an
/// unrelated harness failure, and the off-origin page must never be visited.
fn assert_not_clean(name: &str, out: &Out) {
    assert_ne!(
        out.code,
        Some(0),
        "{name}: off-origin pages entry reported CLEAN (fail-open); stdout: {} stderr: {}",
        out.stdout,
        out.stderr
    );
    assert_eq!(
        out.code,
        Some(2),
        "{name}: expected exit 2 (error); stdout: {} stderr: {}",
        out.stdout,
        out.stderr
    );
    let v: serde_json::Value = serde_json::from_str(out.stdout.trim()).unwrap_or_else(|e| {
        panic!(
            "{name}: stdout is not one JSON object ({e}): {}",
            out.stdout
        )
    });
    assert_eq!(v["status"], "error", "{name}: {}", out.stdout);
    let err = v["error"].as_str().unwrap_or_default();
    assert!(
        err.contains("other.example"),
        "{name}: verdict does not name the off-origin entry: {}",
        out.stdout
    );
    for unrelated in ["no scenario for", "Cannot find module", "bad input"] {
        assert!(
            !err.contains(unrelated) && !out.stderr.contains(unrelated),
            "{name}: non-clean for an unrelated reason ({unrelated}); stdout: {} stderr: {}",
            out.stdout,
            out.stderr
        );
    }
    assert!(
        !out.calls.contains("other.example"),
        "{name}: the off-origin page was navigated to; calls: {}",
        out.calls
    );
}

#[test]
fn absolute_off_origin_pages_entry_is_not_clean() {
    let p = project("", &[]);
    let scenario = serde_json::json!({ "pages": { "http://other.example/x": page(503) } });
    let input = serde_json::json!({ "base_url": BASE, "pages": ["http://other.example/x"] });
    let out = run_script(&p, &input, &scenario);
    assert_not_clean("absolute", &out);
}

#[test]
fn protocol_relative_off_origin_pages_entry_is_not_clean() {
    let p = project("", &[]);
    let scenario = serde_json::json!({ "pages": { "http://other.example/x": page(503) } });
    let input = serde_json::json!({ "base_url": BASE, "pages": ["//other.example/x"] });
    let out = run_script(&p, &input, &scenario);
    assert_not_clean("protocol-relative", &out);
}

#[test]
fn off_origin_entry_beside_same_origin_page_is_not_clean() {
    let p = project("", &[]);
    let scenario = serde_json::json!({
        "pages": { format!("{BASE}/"): page(200), "http://other.example/x": page(503) }
    });
    let input = serde_json::json!({ "base_url": BASE, "pages": ["/", "http://other.example/x"] });
    let out = run_script(&p, &input, &scenario);
    assert_not_clean("mixed", &out);
}

// ---------------------------------------------------- multi-page controls ----

#[test]
fn control_same_origin_pages_are_clean_through_real_script() {
    let p = project("", &["index.html", "about.html"]);
    let scenario = serde_json::json!({ "pages": { "/": page(200), "/about.html": page(200) } });
    let out = run_dir(&p, Where::Root, &scenario);
    assert_eq!(out.code, Some(0), "stderr: {}", out.stderr);
    // both pages were really navigated to (a single-page run would also be clean)
    assert!(
        out.calls.contains("/about.html") && out.calls.matches("\"op\":\"goto\"").count() == 2,
        "expected goto for / and /about.html; calls: {}",
        out.calls
    );
}

#[test]
fn control_same_origin_503_document_is_a_violation() {
    // the only page is /x.html (no index.html), as in sitecraft's `pages = ["/x"]`
    let p = project("", &["x.html"]);
    let scenario = serde_json::json!({ "pages": { "/x.html": page(503) } });
    let out = run_dir(&p, Where::Root, &scenario);
    assert_eq!(out.code, Some(1), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("asset-http-error"),
        "stderr: {}",
        out.stderr
    );
    assert!(out.stderr.contains("/x.html"), "stderr: {}", out.stderr);
}

#[test]
fn control_503_on_one_page_of_a_multi_page_site_is_a_violation() {
    let p = project("", &["index.html", "x.html"]);
    let scenario = serde_json::json!({ "pages": { "/": page(200), "/x.html": page(503) } });
    let out = run_dir(&p, Where::Root, &scenario);
    assert_eq!(out.code, Some(1), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("asset-http-error") && out.stderr.contains("/x.html"),
        "stderr: {}",
        out.stderr
    );
}

// ------------------------------------------------- playwright resolution ----

#[test]
fn playwright_in_app_subdir_named_by_npm_prefix_is_resolved() {
    // webqa has no `npm --prefix` command: the app package is the directory
    // given to `check pages`, and node runs with that directory as cwd. The
    // process cwd is the project root, which has NO playwright, so a run that
    // resolved from the process cwd (or the root) would say "not installed".
    let p = project("app", &["index.html"]);
    let scenario = serde_json::json!({ "pages": { "/": page(200) } });
    let out = run_dir(&p, Where::Site, &scenario);
    assert!(
        !out.stderr.contains("not installed"),
        "playwright is in <root>/app/node_modules (the served app dir), but check pages \
         reported it not installed; exit {:?}; stderr: {}",
        out.code,
        out.stderr
    );
    assert_eq!(
        out.code,
        Some(0),
        "fake playwright answers 200 for the only page: expected CLEAN; stderr: {}",
        out.stderr
    );
}

#[test]
fn control_playwright_nowhere_still_not_installed() {
    let p = project("app", &["index.html"]);
    let scenario = serde_json::json!({ "pages": { "/": page(200) } });
    let out = run_dir(&p, Where::Nowhere, &scenario);
    assert_eq!(out.code, Some(2), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("playwright is not installed"),
        "stderr: {}",
        out.stderr
    );
}

#[test]
fn control_playwright_in_root_is_clean() {
    let p = project("app", &["index.html"]);
    let scenario = serde_json::json!({ "pages": { "/": page(200) } });
    let out = run_dir(&p, Where::Root, &scenario);
    assert_eq!(out.code, Some(0), "stderr: {}", out.stderr);
}
