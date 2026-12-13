//! `webqa check pages` — behaviour tests of the Rust side (ported from
//! sitecraft's `tests/check_pages.rs`, PLAN invariant 7).
//!
//! The Rust side is exercised through the real `webqa` binary with
//! `WEBQA_NODE` pointed at `tests/fixtures/pages/stub-node.sh`, which ignores
//! the script and replays a fixed stdout fixture and exit status. The site
//! directory handed to `webqa check pages` holds one `*.html` per page, so the
//! page list is `["/", "/about.html"]` (webqa serves the directory itself on an
//! ephemeral loopback port, so the base URL is `http://127.0.0.1:<port>`).
//!
//! Contract of the verdict (same as sitecraft): Clean (0) only when node exited
//! 0 and printed one schema-valid JSON object, `pages_checked` equals the page
//! count (>= 1) and `findings` is empty; Violation (1) when findings are
//! non-empty (stderr names every finding's page URL and kind); Undetermined (2)
//! for everything else (node missing, non-zero exit even with valid JSON,
//! empty / non-JSON / trailing garbage / schema mismatch, status other than
//! `ok`, wrong `pages_checked`, zero pages; a missing browser / Playwright is
//! named in the reason).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const BASE: &str = "http://127.0.0.1:";
const PAGES: &[&str] = &["/", "/about"];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pages")
}

/// A site directory with one html file per page, plus an
/// executable copy of the stub (the copy gets mode 755 regardless of how the
/// fixture was checked out).
struct Project {
    dir: tempfile::TempDir,
}

impl Project {
    fn new(pages: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for p in pages {
            let rel = match p.trim_start_matches('/') {
                "" => "index.html".to_string(),
                r => format!("{r}.html"),
            };
            fs::write(
                dir.path().join(rel),
                "<!doctype html><html><body>page</body></html>",
            )
            .unwrap();
        }
        let stub = dir.path().join("stub-node.sh");
        fs::copy(fixtures().join("stub-node.sh"), &stub).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        Project { dir }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn stub(&self) -> PathBuf {
        self.root().join("stub-node.sh")
    }
    fn rec(&self) -> PathBuf {
        self.root().join("rec")
    }
    fn spawned(&self) -> bool {
        self.rec().join("spawned").exists()
    }
}

/// How the stub behaves for one run.
#[derive(Default)]
struct Stub<'a> {
    stdout_fixture: Option<&'a str>,
    stderr: Option<&'a str>,
    exit: i32,
}

struct Out {
    code: Option<i32>,
    stderr: String,
}

fn run_cli(p: &Project, node: &Path, stub: &Stub, base_url: Option<&str>) -> Out {
    // webqa serves the directory itself: there is no base-url override.
    let _ = base_url;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_webqa"));
    cmd.arg("check").arg("pages").arg(p.root());
    cmd.current_dir(p.root())
        .env("WEBQA_NODE", node)
        .env("WEBQA_STATE_DIR", p.root().join("state"))
        .env("STUB_RECORD_DIR", p.rec())
        .env("STUB_EXIT", stub.exit.to_string())
        .env_remove("STUB_STDOUT_FILE")
        .env_remove("STUB_STDERR");
    if let Some(f) = stub.stdout_fixture {
        cmd.env("STUB_STDOUT_FILE", fixtures().join(f));
    }
    if let Some(e) = stub.stderr {
        cmd.env("STUB_STDERR", e);
    }
    let out = cmd.output().unwrap();
    Out {
        code: out.status.code(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn run_stub(stub: &Stub) -> (Project, Out) {
    let p = Project::new(PAGES);
    let out = run_cli(&p, &p.stub(), stub, None);
    (p, out)
}

fn fixture_run(name: &str, exit: i32) -> (Project, Out) {
    run_stub(&Stub {
        stdout_fixture: Some(name),
        stderr: None,
        exit,
    })
}

/// exit 2 *and* node was actually spawned: the undetermined answer came from
/// judging the script's result, not from never getting that far.
fn assert_undetermined_after_spawn(name: &str, p: &Project, out: &Out) {
    assert_eq!(
        out.code,
        Some(2),
        "{name}: expected exit 2 (undetermined); stderr: {}",
        out.stderr
    );
    assert!(
        p.spawned(),
        "{name}: node (the stub) was never spawned, so the result was not judged; stderr: {}",
        out.stderr
    );
}

// ---------------------------------------------------------------- clean ----

#[test]
fn zero_findings_with_all_pages_checked_is_clean() {
    let (p, out) = fixture_run("clean.json", 0);
    assert_eq!(out.code, Some(0), "stderr: {}", out.stderr);
    assert!(p.spawned());
}

#[test]
fn invocation_follows_the_contract() {
    let (p, out) = fixture_run("clean.json", 0);
    assert_eq!(out.code, Some(0), "stderr: {}", out.stderr);
    let rec = p.rec();
    assert_eq!(fs::read_to_string(rec.join("argc")).unwrap(), "2");
    let script = PathBuf::from(fs::read_to_string(rec.join("script")).unwrap());
    assert!(script.is_absolute(), "script path not absolute: {script:?}");
    assert_eq!(
        script.file_name().and_then(|s| s.to_str()),
        Some("check-pages.mjs")
    );
    assert!(
        rec.join("script_exists").exists(),
        "script {script:?} did not exist when node was spawned"
    );
    let input: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(rec.join("input")).unwrap()).unwrap();
    assert!(
        input["base_url"].as_str().unwrap().starts_with(BASE),
        "base_url must be a loopback origin: {input}"
    );
    assert_eq!(input["pages"], serde_json::json!(["/", "/about.html"]));
    let cwd = fs::read_to_string(rec.join("cwd")).unwrap();
    assert_eq!(
        PathBuf::from(cwd.trim()),
        p.root().canonicalize().unwrap(),
        "node must run with the project root as cwd"
    );
}

// ------------------------------------------------------------ violation ----

fn assert_violation(fixture: &str, kind: &str) {
    let (p, out) = fixture_run(fixture, 0);
    assert_eq!(
        out.code,
        Some(1),
        "{fixture}: expected exit 1; stderr: {}",
        out.stderr
    );
    assert!(p.spawned());
    assert!(
        out.stderr.contains("http://127.0.0.1:5173/about"),
        "{fixture}: stderr must name the page URL: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains(kind),
        "{fixture}: stderr must name the kind {kind}: {}",
        out.stderr
    );
}

#[test]
fn console_error_is_a_violation() {
    assert_violation("finding-console-error.json", "console-error");
}

#[test]
fn page_error_is_a_violation() {
    assert_violation("finding-page-error.json", "page-error");
}

#[test]
fn same_origin_asset_http_error_is_a_violation() {
    assert_violation("finding-asset-http-error.json", "asset-http-error");
}

#[test]
fn same_origin_broken_link_is_a_violation() {
    assert_violation("finding-broken-link.json", "broken-link");
}

// --------------------------------------------------------- undetermined ----

#[test]
fn zero_pages_in_config_never_spawns_node() {
    let p = Project::new(&[]);
    let out = run_cli(
        &p,
        &p.stub(),
        &Stub {
            stdout_fixture: Some("clean.json"),
            ..Stub::default()
        },
        None,
    );
    assert_eq!(out.code, Some(2), "stderr: {}", out.stderr);
    assert!(!p.spawned(), "node must not be spawned for zero pages");
}

#[test]
fn browser_missing_status_is_undetermined() {
    for exit in [3, 0] {
        let (p, out) = fixture_run("browser-missing.json", exit);
        assert_undetermined_after_spawn("browser-missing.json", &p, &out);
        assert!(
            out.stderr.to_lowercase().contains("browser"),
            "exit {exit}: reason must say the browser is missing: {}",
            out.stderr
        );
    }
}

#[test]
fn executable_doesnt_exist_on_stderr_is_undetermined() {
    let (p, out) = run_stub(&Stub {
        stdout_fixture: None,
        stderr: Some(
            "browserType.launch: Executable doesn't exist at /x/Chromium\n\
             Looks like Playwright was just installed. Please run: npx playwright install",
        ),
        exit: 1,
    });
    assert_undetermined_after_spawn("executable-doesnt-exist", &p, &out);
    assert!(
        out.stderr.to_lowercase().contains("browser"),
        "reason must say the browser is missing: {}",
        out.stderr
    );
}

#[test]
fn playwright_missing_is_undetermined() {
    let (p, out) = fixture_run("playwright-missing.json", 4);
    assert_undetermined_after_spawn("playwright-missing.json", &p, &out);
    assert!(
        out.stderr.to_lowercase().contains("playwright"),
        "{}",
        out.stderr
    );

    let (p, out) = run_stub(&Stub {
        stdout_fixture: None,
        stderr: Some(
            "Error: Cannot find module 'playwright'\nRequire stack:\n- /x/__sitecraft__.cjs",
        ),
        exit: 1,
    });
    assert_undetermined_after_spawn("cannot-find-module", &p, &out);
    assert!(
        out.stderr.to_lowercase().contains("playwright"),
        "{}",
        out.stderr
    );
}

#[test]
fn missing_node_executable_is_undetermined() {
    let p = Project::new(PAGES);
    let missing = p.root().join("no-such-node-webqa");
    let out = run_cli(&p, &missing, &Stub::default(), None);
    assert_eq!(out.code, Some(2), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("no-such-node-webqa"),
        "reason must name the node executable that could not be run: {}",
        out.stderr
    );
}

#[test]
fn empty_stdout_is_undetermined() {
    let (p, out) = run_stub(&Stub::default());
    assert_undetermined_after_spawn("empty stdout", &p, &out);
}

#[test]
fn malformed_or_mismatched_stdout_is_undetermined() {
    for name in [
        "not-json.txt",
        "trailing-garbage.txt",
        "top-level-array.json",
        "wrong-schema-tag.json",
        "missing-schema-tag.json",
        "missing-pages-checked.json",
        "missing-findings.json",
        "findings-not-array.json",
        "unknown-kind.json",
        "finding-without-page.json",
        "unknown-status.json",
    ] {
        let (p, out) = fixture_run(name, 0);
        assert_undetermined_after_spawn(name, &p, &out);
    }
}

#[test]
fn zero_or_partial_pages_checked_is_undetermined() {
    for name in ["zero-checked.json", "partial-checked.json"] {
        let (p, out) = fixture_run(name, 0);
        assert_undetermined_after_spawn(name, &p, &out);
    }
}

#[test]
fn valid_json_with_nonzero_exit_is_undetermined() {
    for (name, exit) in [
        ("clean.json", 1),
        ("clean.json", 2),
        ("finding-console-error.json", 1),
    ] {
        let (p, out) = fixture_run(name, exit);
        assert_undetermined_after_spawn(&format!("{name} exit {exit}"), &p, &out);
    }
}
