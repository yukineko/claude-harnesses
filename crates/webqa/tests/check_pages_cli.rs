#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 2 (docs/DESIGN-fde-stage1-prep.md section 5, PLAN invariant 7): webqa must take over
//! sitecraft's "broken page" completion check, so demoting sitecraft does not leave a gap.
//!
//! TEST-AUTHOR ASSUMPTIONS (the design doc leaves the interface open; the implementer may
//! change these only together with these tests):
//!   * Interface: CLI subcommand `webqa check pages <dir|url>`.
//!     - `<dir>`: a static site directory that webqa serves itself on a loopback port and visits
//!       every `*.html` page of (starting at `/`).
//!     - `<url>`: an already running origin (not exercised here; no network in tests).
//!   * Exit codes mirror sitecraft `check pages`: 0 = clean, 1 = violation, 2 = undetermined.
//!   * Findings are named on stdout+stderr with sitecraft's kind words: `console-error`,
//!     `page-error`, `broken-link`, and the page path.
//!   * Env `WEBQA_NODE` = the node program used to run the bundled browser script (sitecraft has
//!     `SITECRAFT_NODE`). A program that cannot start must give exit 2, never 0.
//!   * Real detection needs node + Playwright + a browser. Where they are missing the correct
//!     webqa answer is exit 2 (undetermined), so the violation tests below would fail with 2,
//!     not pass vacuously: they pin exit code 1 and the finding kind.
//!
//! The five detection tests (four violations and `healthy_site_is_clean`) are `#[ignore]` because
//! they need node + Playwright + chromium; the undetermined tests run by default. Run the
//! ignored ones with NODE_PATH pointing at a `node_modules` that has `playwright`, and
//! PLAYWRIGHT_BROWSERS_PATH at a browser cache whose chromium-headless-shell revision matches it:
//! `cargo test -p webqa --test check_pages_cli -- --ignored`.
//! (Observed 5/5 on 2026-12-14 with playwright 1.64.0 and chromium-headless-shell 1248, macOS.)

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

fn site(files: &[(&str, &str)]) -> TempDir {
    let d = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = d.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    d
}

fn run(dir: &Path, node: Option<&str>) -> (Option<i32>, String) {
    let home = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_webqa"));
    cmd.args(["check", "pages"])
        .arg(dir)
        .env("HOME", home.path())
        .env_remove("WEBQA_NODE");
    if let Some(n) = node {
        cmd.env("WEBQA_NODE", n);
    }
    let out: Output = cmd.output().expect("spawn webqa");
    (
        out.status.code(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

/// The subcommand must exist: clap's usage error also exits 2, which would fake "undetermined".
fn assert_subcommand_exists(text: &str) {
    assert!(
        !text.contains("unrecognized subcommand") && !text.contains("Usage:"),
        "`webqa check pages` is not implemented: {text}"
    );
}

fn assert_violation(dir: &Path, kind: &str) {
    let (code, text) = run(dir, None);
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(1),
        "expected violation exit 1 for {kind}; output:\n{text}"
    );
    assert!(
        text.contains(kind),
        "output must name the kind {kind}:\n{text}"
    );
}

const OK_INDEX: &str = "<!doctype html><html><body><h1>ok</h1></body></html>";

#[test]
#[ignore = "needs node + Playwright + chromium (NODE_PATH, PLAYWRIGHT_BROWSERS_PATH); run with --ignored"]
fn console_error_is_a_violation() {
    let d = site(&[(
        "index.html",
        "<!doctype html><html><body><script>console.error('boom')</script></body></html>",
    )]);
    assert_violation(d.path(), "console-error");
}

#[test]
#[ignore = "needs node + Playwright + chromium (NODE_PATH, PLAYWRIGHT_BROWSERS_PATH); run with --ignored"]
fn page_error_is_a_violation() {
    let d = site(&[(
        "index.html",
        "<!doctype html><html><body><script>throw new Error('uncaught')</script></body></html>",
    )]);
    assert_violation(d.path(), "page-error");
}

#[test]
#[ignore = "needs node + Playwright + chromium (NODE_PATH, PLAYWRIGHT_BROWSERS_PATH); run with --ignored"]
fn same_origin_broken_link_is_a_violation() {
    let d = site(&[(
        "index.html",
        "<!doctype html><html><body><a href=\"/missing.html\">gone</a></body></html>",
    )]);
    assert_violation(d.path(), "broken-link");
}

#[test]
#[ignore = "needs node + Playwright + chromium (NODE_PATH, PLAYWRIGHT_BROWSERS_PATH); run with --ignored"]
fn same_origin_asset_http_error_is_a_violation() {
    let d = site(&[(
        "index.html",
        "<!doctype html><html><head><script src=\"/nope.js\"></script></head><body></body></html>",
    )]);
    assert_violation(d.path(), "asset-http-error");
}

/// Control: the same harness on a healthy site is clean, so the violation tests above fail for
/// the injected defect and not because the check always fails. Needs node+Playwright+browser.
#[test]
#[ignore = "needs node + Playwright + chromium (NODE_PATH, PLAYWRIGHT_BROWSERS_PATH); run with --ignored"]
fn healthy_site_is_clean() {
    let d = site(&[("index.html", OK_INDEX)]);
    let (code, text) = run(d.path(), None);
    assert_subcommand_exists(&text);
    assert_eq!(code, Some(0), "healthy site must be clean; output:\n{text}");
}

#[test]
fn node_that_cannot_start_is_undetermined_not_clean() {
    let d = site(&[("index.html", OK_INDEX)]);
    let (code, text) = run(d.path(), Some("/nonexistent/webqa-test-node"));
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(2),
        "undeterminable must exit 2, never 0; output:\n{text}"
    );
    assert!(
        text.to_lowercase().contains("undetermined"),
        "output must say undetermined:\n{text}"
    );
}

#[test]
fn unreadable_site_dir_is_undetermined_not_clean() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("no-such-site");
    let (code, text) = run(&missing, None);
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(2),
        "missing fixture must exit 2, never 0; output:\n{text}"
    );
    assert!(
        text.to_lowercase().contains("undetermined"),
        "output must say undetermined:\n{text}"
    );
}

#[test]
fn site_dir_without_any_html_page_is_undetermined_not_clean() {
    // empty set of pages must not read as "nothing wrong" (CLAUDE.md section 3)
    let d = site(&[("readme.txt", "no pages here")]);
    let (code, text) = run(d.path(), None);
    assert_subcommand_exists(&text);
    assert_eq!(code, Some(2), "zero pages must exit 2; output:\n{text}");
}
