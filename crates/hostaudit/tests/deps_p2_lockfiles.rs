//! P2 contract tests (independent author, RED before implementation):
//! multi-ecosystem lockfile handling of `hostaudit deps scan <repo> --json`.
//! Same seams as `deps_p1_contract.rs`: HOME-based state dir `~/.hostaudit`,
//! `HOSTAUDIT_OSV_API_URL=file://<dir>` (reads `<dir>/querybatch.json`),
//! `HOSTAUDIT_KEV_URL=file://<file>`, and the recorded outgoing body
//! `~/.hostaudit/last-osv-query.json` (`{"queries":[{"package":{"name",
//! "ecosystem"},"version"}]}`) which is what these tests treat as "what left
//! the machine".
//!
//! Contract names the implementer must follow (chosen by the test author where
//! the spec was open):
//! * OSV ecosystem strings in the query body: `crates.io`, `npm`, `PyPI`, `Go`.
//! * Go versions are sent exactly as written in go.mod (`v0.3.0`, with `v`).
//! * Findings are keyed by `package` (npm scoped names keep the `@scope/`
//!   prefix; Go uses the module path). Anything not sent is still listed with
//!   a `status` (`not_applicable` / `undetermined`) so it is never silent.
//! * `reason` of an undetermined finding that was deliberately not sent
//!   contains `not queried`; an unsupported lockfile type (Gemfile.lock,
//!   composer.lock) makes the report `undetermined` with `unsupported` in the
//!   output.
//! * package-lock.json lockfileVersion 2/3 are read via `packages`;
//!   lockfileVersion 1 (`dependencies` only) is undetermined with
//!   `unsupported` in the output, exit 1. pnpm workspace members are the
//!   `link:` entries under `importers:`; a `packages:` entry is always a
//!   registry package (no name-match exemption, also for yarn v1).
//! * One OSV querybatch per scan; the file:// fixture therefore holds exactly
//!   as many results as packages expected to be sent.
//!
//! Every test sets/clears HOME, GOPRIVATE, GONOPROXY, GONOSUMDB; no network.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

type Sent = (String, String, String);

struct Env {
    _tmp: TempDir,
    root: PathBuf,
    extra: Vec<(&'static str, String)>,
}

impl Env {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["repo", "home", "osv"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let e = Env {
            _tmp: tmp,
            root,
            extra: Vec::new(),
        };
        fs::write(
            e.root.join("kev.json"),
            json!({"vulnerabilities": [{"cveID": "CVE-2000-0000"}]}).to_string(),
        )
        .unwrap();
        e
    }
    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }
    fn state(&self) -> PathBuf {
        self.root.join("home").join(".hostaudit")
    }
    /// Write `<repo>/<rel>` (creating parents).
    fn w(&self, rel: &str, text: &str) {
        let p = self.repo().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn env(&mut self, k: &'static str, v: &str) {
        self.extra.push((k, v.to_string()));
    }
    /// OSV fixture answering `n` queries with "no vulns".
    fn osv_clean(&self, n: usize) {
        let results: Vec<Value> = (0..n).map(|_| json!({})).collect();
        fs::write(
            self.root.join("osv/querybatch.json"),
            json!({ "results": results }).to_string(),
        )
        .unwrap();
    }
    fn scan(&self) -> (i32, Value, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hostaudit"));
        // env_clear: HOSTAUDIT_NOW, NPM_CONFIG_*, PIP_*, UV_*, GO* must not leak in
        c.args(["deps", "scan", self.repo().to_str().unwrap(), "--json"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.root.join("home"))
            .env(
                "HOSTAUDIT_OSV_API_URL",
                format!("file://{}", self.root.join("osv").display()),
            )
            .env(
                "HOSTAUDIT_KEV_URL",
                format!("file://{}", self.root.join("kev.json").display()),
            )
            .env_remove("HOSTAUDIT_MAX_AGE_HOURS")
            .env_remove("GOPRIVATE")
            .env_remove("GONOPROXY")
            .env_remove("GONOSUMDB");
        for (k, v) in &self.extra {
            c.env(k, v);
        }
        let out = c.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let j = serde_json::from_str(&stdout).unwrap_or(Value::Null);
        (out.status.code().unwrap_or(-1), j, stdout)
    }
    /// What was recorded as sent to OSV: sorted (ecosystem, name, version).
    /// Missing file = nothing was sent.
    fn sent(&self) -> Vec<Sent> {
        let Ok(text) = fs::read_to_string(self.state().join("last-osv-query.json")) else {
            return Vec::new();
        };
        let q: Value = serde_json::from_str(&text).unwrap();
        let mut v: Vec<Sent> = q["queries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["package"]["ecosystem"].as_str().unwrap().to_string(),
                    e["package"]["name"].as_str().unwrap().to_string(),
                    e["version"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        v.sort();
        v
    }
}

fn t(eco: &str, name: &str, ver: &str) -> Sent {
    (eco.into(), name.into(), ver.into())
}

fn sorted(mut v: Vec<Sent>) -> Vec<Sent> {
    v.sort();
    v
}

fn finding<'a>(j: &'a Value, name: &str) -> &'a Value {
    j["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("no findings array in {j}"))
        .iter()
        .find(|f| f["package"] == name)
        .unwrap_or_else(|| panic!("no finding for {name} in {j}"))
}

fn assert_status(j: &Value, name: &str, want: &str, raw: &str) {
    assert_eq!(finding(j, name)["status"], want, "{name}: {raw}");
}

fn assert_not_queried(j: &Value, name: &str, raw: &str) {
    assert_status(j, name, "undetermined", raw);
    let reason = finding(j, name)["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("not queried"),
        "{name}: reason {reason:?} must say `not queried`: {raw}"
    );
}

fn cpkg(name: &str, ver: &str, source: Option<&str>) -> String {
    let mut s = format!("[[package]]\nname = \"{name}\"\nversion = \"{ver}\"\n");
    if let Some(src) = source {
        s.push_str(&format!("source = \"{src}\"\n"));
    }
    s.push('\n');
    s
}

fn cargo_lock(pkgs: &[String]) -> String {
    format!("version = 3\n\n{}", pkgs.concat())
}

fn member_manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n")
}

// ---------------------------------------------------------------- Cargo

#[test]
fn cargo_workspace_members_are_not_applicable_and_exclude_is_honoured() {
    let e = Env::new();
    e.w(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\", \"tools/x\"]\nexclude = [\"crates/skipme\"]\n",
    );
    for (dir, name) in [
        ("crates/a", "a"),
        ("crates/b", "b"),
        ("crates/skipme", "skipme"),
        ("tools/x", "x"),
    ] {
        e.w(&format!("{dir}/Cargo.toml"), &member_manifest(name));
    }
    e.w(
        "Cargo.lock",
        &cargo_lock(&[
            cpkg("a", "0.1.0", None),
            cpkg("b", "0.1.0", None),
            cpkg("x", "0.1.0", None),
            cpkg("skipme", "0.1.0", None),
            cpkg("dep", "1.0.0", Some(CRATES_IO)),
        ]),
    );
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_eq!(e.sent(), vec![t("crates.io", "dep", "1.0.0")], "{raw}");
    for m in ["a", "b", "x"] {
        assert_status(&j, m, "not_applicable", &raw);
    }
    // excluded from the workspace => a sourceless package we know nothing about
    assert_not_queried(&j, "skipme", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn cargo_root_package_is_not_applicable() {
    let e = Env::new();
    e.w("Cargo.toml", &member_manifest("rootpkg"));
    e.w(
        "Cargo.lock",
        &cargo_lock(&[
            cpkg("rootpkg", "0.1.0", None),
            cpkg("dep", "1.0.0", Some(CRATES_IO)),
        ]),
    );
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_eq!(e.sent(), vec![t("crates.io", "dep", "1.0.0")], "{raw}");
    assert_status(&j, "rootpkg", "not_applicable", &raw);
    assert_eq!(code, 0, "{raw}");
}

#[test]
fn cargo_sourceless_outside_members_git_and_private_registry_are_undetermined() {
    let e = Env::new();
    e.w("Cargo.toml", "[workspace]\nmembers = [\"crates/a\"]\n");
    e.w("crates/a/Cargo.toml", &member_manifest("a"));
    e.w(
        "Cargo.lock",
        &cargo_lock(&[
            cpkg("a", "0.1.0", None),
            cpkg("stranger", "0.1.0", None),
            cpkg("gitdep", "0.2.0", Some("git+https://example.com/x/y#abc")),
            cpkg(
                "privdep",
                "0.3.0",
                Some("registry+https://crates.internal.example/index"),
            ),
            cpkg("dep", "1.0.0", Some(CRATES_IO)),
        ]),
    );
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_eq!(e.sent(), vec![t("crates.io", "dep", "1.0.0")], "{raw}");
    assert_status(&j, "a", "not_applicable", &raw);
    for n in ["stranger", "gitdep", "privdep"] {
        assert_not_queried(&j, n, &raw);
    }
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn cargo_sourceless_without_root_manifest_stays_undetermined() {
    let e = Env::new();
    e.w("Cargo.lock", &cargo_lock(&[cpkg("orphan", "0.1.0", None)]));
    let (code, j, raw) = e.scan();
    assert!(e.sent().is_empty(), "{raw}");
    assert_not_queried(&j, "orphan", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn cargo_sourceless_with_unparsable_root_manifest_stays_undetermined() {
    let e = Env::new();
    e.w("Cargo.toml", "[workspace\nmembers = [");
    e.w("Cargo.lock", &cargo_lock(&[cpkg("orphan", "0.1.0", None)]));
    let (code, j, raw) = e.scan();
    assert!(e.sent().is_empty(), "{raw}");
    assert_not_queried(&j, "orphan", &raw);
    assert_eq!(code, 1, "{raw}");
}

// ------------------------------------------------------- package-lock.json

fn npm_lock_v3() -> String {
    json!({
        "name": "rootapp", "lockfileVersion": 3,
        "packages": {
            "": {"name": "rootapp", "version": "1.0.0", "workspaces": ["packages/*"]},
            "node_modules/ws-a": {"resolved": "packages/a", "link": true},
            "packages/a": {"name": "ws-a", "version": "1.0.0"},
            "node_modules/left-pad": {"version": "1.3.0",
                "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz",
                "integrity": "sha512-x"},
            "node_modules/@scope/pub": {"version": "2.0.0",
                "resolved": "https://registry.npmjs.org/@scope/pub/-/pub-2.0.0.tgz"},
            "node_modules/privpkg": {"version": "3.0.0",
                "resolved": "https://npm.internal.example/privpkg/-/privpkg-3.0.0.tgz"},
            "node_modules/noresolved": {"version": "4.0.0"},
            "node_modules/lookalike": {"version": "5.0.0",
                "resolved": "https://registry.npmjs.org.evil.example/lookalike-5.0.0.tgz"}
        }
    })
    .to_string()
}

#[test]
fn npm_lock_v2_is_parsed_via_packages_like_v3() {
    let e = Env::new();
    let mut v: Value = serde_json::from_str(&npm_lock_v3()).unwrap();
    v["lockfileVersion"] = json!(2);
    // v2 also carries the legacy `dependencies` tree; `packages` is the source
    v["dependencies"] = json!({"left-pad": {"version": "1.3.0"}});
    e.w("package-lock.json", &v.to_string());
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("npm", "left-pad", "1.3.0"),
            t("npm", "@scope/pub", "2.0.0")
        ]),
        "{raw}"
    );
    assert_not_queried(&j, "privpkg", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn npm_lock_v1_dependencies_only_is_undetermined_never_clean() {
    let e = Env::new();
    e.w(
        "package-lock.json",
        &json!({"name": "x", "lockfileVersion": 1, "dependencies": {
            "left-pad": {"version": "1.3.0",
                "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz"}
        }})
        .to_string(),
    );
    let (code, j, raw) = e.scan();
    assert!(e.sent().is_empty(), "{raw}");
    assert_eq!(j["status"], "undetermined", "{raw}");
    assert!(raw.contains("unsupported"), "{raw}");
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn npm_lock_v3_sends_only_public_registry_packages() {
    let e = Env::new();
    e.w("package-lock.json", &npm_lock_v3());
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("npm", "left-pad", "1.3.0"),
            t("npm", "@scope/pub", "2.0.0")
        ]),
        "{raw}"
    );
    for n in ["privpkg", "noresolved", "lookalike"] {
        assert_not_queried(&j, n, &raw);
    }
    assert_status(&j, "ws-a", "not_applicable", &raw);
    assert_eq!(code, 1, "{raw}");
}

// ---------------------------------------------------------------- pnpm

const PNPM_LOCK: &str = r#"lockfileVersion: '9.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

importers:

  .:
    dependencies:
      left-pad:
        specifier: ^1.3.0
        version: 1.3.0
      ws-a:
        specifier: workspace:*
        version: link:packages/a

  packages/a:
    dependencies:
      '@scope/pkg':
        specifier: ^2.0.0
        version: 2.0.0

packages:

  '@scope/pkg@2.0.0':
    resolution: {integrity: sha512-bbb}

  left-pad@1.3.0:
    resolution: {integrity: sha512-aaa}

snapshots:

  '@scope/pkg@2.0.0': {}

  left-pad@1.3.0: {}
"#;

/// A registry entry that merely shares a workspace member's name.
const PNPM_LOCK_SAME_NAME: &str = r#"lockfileVersion: '9.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

importers:

  .:
    dependencies:
      ws-a:
        specifier: workspace:*
        version: link:packages/a

packages:

  left-pad@1.3.0:
    resolution: {integrity: sha512-aaa}

  ws-a@9.9.9:
    resolution: {integrity: sha512-ccc}

snapshots:

  left-pad@1.3.0: {}

  ws-a@9.9.9: {}
"#;

fn pnpm_env() -> Env {
    let e = Env::new();
    e.w("pnpm-lock.yaml", PNPM_LOCK);
    e.w("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    e.w(
        "packages/a/package.json",
        r#"{"name":"ws-a","version":"1.0.0"}"#,
    );
    e
}

#[test]
fn pnpm_packages_are_default_registry_and_members_not_applicable() {
    let e = pnpm_env();
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("npm", "left-pad", "1.3.0"),
            t("npm", "@scope/pkg", "2.0.0")
        ]),
        "{raw}"
    );
    assert_status(&j, "ws-a", "not_applicable", &raw);
    assert_eq!(code, 0, "{raw}");
}

#[test]
fn pnpm_registry_package_sharing_a_member_name_is_still_sent() {
    let e = Env::new();
    e.w("pnpm-lock.yaml", PNPM_LOCK_SAME_NAME);
    e.w("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    e.w(
        "packages/a/package.json",
        r#"{"name":"ws-a","version":"1.0.0"}"#,
    );
    e.osv_clean(2);
    let (_code, j, raw) = e.scan();
    // no name-match exemption: a `packages:` entry is a registry package
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("npm", "left-pad", "1.3.0"),
            t("npm", "ws-a", "9.9.9")
        ]),
        "{raw}"
    );
    assert_status(&j, "ws-a", "clean", &raw);
}

#[test]
fn pnpm_scope_override_in_npmrc_is_undetermined_and_not_sent() {
    let e = pnpm_env();
    e.w(".npmrc", "@scope:registry=https://npm.internal.example/\n");
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_eq!(e.sent(), vec![t("npm", "left-pad", "1.3.0")], "{raw}");
    assert_not_queried(&j, "@scope/pkg", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn pnpm_default_registry_override_sends_nothing() {
    let e = pnpm_env();
    e.w(".npmrc", "registry=https://npm.internal.example/\n");
    let (code, j, raw) = e.scan();
    assert!(e.sent().is_empty(), "{raw}");
    assert_not_queried(&j, "left-pad", &raw);
    assert_not_queried(&j, "@scope/pkg", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn pnpm_unreadable_npmrc_is_undetermined() {
    let e = pnpm_env();
    // a directory where .npmrc should be: cannot be read as a file
    fs::create_dir_all(e.repo().join(".npmrc")).unwrap();
    let (code, j, raw) = e.scan();
    assert!(e.sent().is_empty(), "{raw}");
    assert_status(&j, "left-pad", "undetermined", &raw);
    assert_status(&j, "@scope/pkg", "undetermined", &raw);
    assert_eq!(code, 1, "{raw}");
}

// ---------------------------------------------------------------- yarn

const YARN_LOCK: &str = "# yarn lockfile v1\n\n\n\
left-pad@^1.3.0:\n  version \"1.3.0\"\n  resolved \"https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz#abc\"\n  integrity sha512-aaa\n\n\
\"@scope/pub@^2.0.0\":\n  version \"2.0.0\"\n  resolved \"https://registry.npmjs.org/@scope/pub/-/pub-2.0.0.tgz#def\"\n\n\
privpkg@^3.0.0:\n  version \"3.0.0\"\n  resolved \"https://npm.internal.example/privpkg/-/privpkg-3.0.0.tgz#ghi\"\n\n\
noresolved@^4.0.0:\n  version \"4.0.0\"\n\n\
ws-a@1.0.0:\n  version \"1.0.0\"\n";

#[test]
fn yarn_v1_sends_only_public_resolved_and_no_name_match_exemption() {
    let e = Env::new();
    e.w("yarn.lock", YARN_LOCK);
    e.w(
        "package.json",
        r#"{"name":"root","private":true,"workspaces":["packages/*"]}"#,
    );
    e.w(
        "packages/a/package.json",
        r#"{"name":"ws-a","version":"1.0.0"}"#,
    );
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("npm", "left-pad", "1.3.0"),
            t("npm", "@scope/pub", "2.0.0")
        ]),
        "{raw}"
    );
    assert_not_queried(&j, "privpkg", &raw);
    assert_not_queried(&j, "noresolved", &raw);
    // yarn v1 never lists members; an entry without `resolved` is no member by name
    assert_not_queried(&j, "ws-a", &raw);
    assert_eq!(code, 1, "{raw}");
}

// ------------------------------------------------------- poetry / uv / pip

#[test]
fn poetry_lock_default_and_pypi_sent_other_sources_undetermined_own_package_na() {
    let e = Env::new();
    e.w(
        "pyproject.toml",
        "[tool.poetry]\nname = \"myapp\"\nversion = \"0.1.0\"\n",
    );
    e.w(
        "poetry.lock",
        "[[package]]\nname = \"flask\"\nversion = \"2.0.0\"\n\n\
[[package]]\nname = \"requests\"\nversion = \"2.31.0\"\n\n[package.source]\ntype = \"legacy\"\nurl = \"https://pypi.org/simple\"\nreference = \"pypi\"\n\n\
[[package]]\nname = \"intpkg\"\nversion = \"1.0.0\"\n\n[package.source]\ntype = \"legacy\"\nurl = \"https://pypi.internal.example/simple\"\nreference = \"corp\"\n\n\
[[package]]\nname = \"gitpkg\"\nversion = \"1.1.0\"\n\n[package.source]\ntype = \"git\"\nurl = \"https://example.com/x/y.git\"\nreference = \"main\"\n\n\
[[package]]\nname = \"myapp\"\nversion = \"0.1.0\"\n\n[package.source]\ntype = \"directory\"\nurl = \".\"\n\n\
[metadata]\nlock-version = \"2.0\"\n",
    );
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("PyPI", "flask", "2.0.0"),
            t("PyPI", "requests", "2.31.0")
        ]),
        "{raw}"
    );
    assert_not_queried(&j, "intpkg", &raw);
    assert_not_queried(&j, "gitpkg", &raw);
    assert_status(&j, "myapp", "not_applicable", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn uv_lock_pypi_sent_other_sources_undetermined_own_package_na() {
    let e = Env::new();
    e.w(
        "pyproject.toml",
        "[project]\nname = \"myapp\"\nversion = \"0.1.0\"\n",
    );
    e.w(
        "uv.lock",
        "version = 1\n\n\
[[package]]\nname = \"flask\"\nversion = \"2.0.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n\n\
[[package]]\nname = \"pandas\"\nversion = \"2.2.0\"\nsource = { registry = \"https://files.pythonhosted.org/simple\" }\n\n\
[[package]]\nname = \"intpkg\"\nversion = \"1.0.0\"\nsource = { registry = \"https://pypi.internal.example/simple\" }\n\n\
[[package]]\nname = \"gitpkg\"\nversion = \"1.1.0\"\nsource = { git = \"https://example.com/x/y.git\" }\n\n\
[[package]]\nname = \"myapp\"\nversion = \"0.1.0\"\nsource = { editable = \".\" }\n",
    );
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("PyPI", "flask", "2.0.0"),
            t("PyPI", "pandas", "2.2.0")
        ]),
        "{raw}"
    );
    assert_not_queried(&j, "intpkg", &raw);
    assert_not_queried(&j, "gitpkg", &raw);
    assert_status(&j, "myapp", "not_applicable", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn requirements_pins_are_sent_and_everything_else_is_undetermined() {
    // The name is historical: since the user ruling of 2026-12-06, requirements
    // pins are never sent to OSV and every requirements package is undetermined.
    let e = Env::new();
    e.w(
        "requirements.txt",
        "flask==2.0.0\nrequests>=2.0\nthing @ https://example.com/thing-1.0.whl\n-e .\n",
    );
    e.w("requirements-dev.txt", "pytest==8.0.0\n");
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert!(
        e.sent().is_empty(),
        "user ruling 2026-12-06: requirements pins are never sent to OSV: sent {:?}: {raw}",
        e.sent()
    );
    for name in ["flask", "pytest", "requests", "thing"] {
        assert_status(&j, name, "undetermined", &raw);
        let reason = finding(&j, name)["reason"]
            .as_str()
            .unwrap_or("")
            .to_lowercase();
        assert!(
            reason.contains("public"),
            "user ruling 2026-12-06: {name}: reason {reason:?} must say the pip index cannot be proven public by static scan: {raw}"
        );
    }
    assert_eq!(
        code, 1,
        "user ruling 2026-12-06: a repo with requirements packages exits 1: {raw}"
    );
}

#[test]
fn requirements_with_custom_index_sends_nothing() {
    for flag in [
        "--index-url https://pypi.internal.example/simple",
        "--extra-index-url https://pypi.internal.example/simple",
    ] {
        let e = Env::new();
        e.w("requirements.txt", &format!("{flag}\ninternalpkg==1.0.0\n"));
        let (code, j, raw) = e.scan();
        assert!(e.sent().is_empty(), "{flag}: {raw}");
        assert_eq!(j["status"], "undetermined", "{flag}: {raw}");
        assert_eq!(code, 1, "{flag}: {raw}");
    }
}

// ---------------------------------------------------------------- Go

const GO_MOD: &str = "module example.com/app\n\ngo 1.21\n\nrequire (\n\
\tgolang.org/x/text v0.3.0\n\
\tcorp.example.com/lib v1.0.0\n\
\tgit.internal.example.com/svc v1.1.0\n\
\tgitlab.example.com/team/lib v1.2.0\n\
\texample.org/old v1.3.0\n\
\texample.org/fork v1.4.0\n\
)\n\n\
replace example.org/old => ../local\n\
replace example.org/fork v1.4.0 => example.net/fork v1.4.1\n";

fn go_env() -> Env {
    let e = Env::new();
    e.w("go.mod", GO_MOD);
    // go.sum is not a version source: this must never be sent
    e.w(
        "go.sum",
        "badmod v9.9.9 h1:aaa=\ngolang.org/x/text v0.3.0 h1:bbb=\n",
    );
    e
}

#[test]
fn go_mod_require_is_sent_with_go_ecosystem_and_replace_is_undetermined() {
    let e = go_env();
    e.osv_clean(4);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        sorted(vec![
            t("Go", "golang.org/x/text", "v0.3.0"),
            t("Go", "corp.example.com/lib", "v1.0.0"),
            t("Go", "git.internal.example.com/svc", "v1.1.0"),
            t("Go", "gitlab.example.com/team/lib", "v1.2.0"),
        ]),
        "{raw}"
    );
    assert_not_queried(&j, "example.org/old", &raw);
    assert_not_queried(&j, "example.org/fork", &raw);
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn go_private_env_patterns_keep_matching_modules_off_the_wire() {
    let mut e = go_env();
    e.env("GOPRIVATE", "corp.example.com");
    e.env("GONOPROXY", "*.internal.example.com");
    e.env("GONOSUMDB", "gitlab.example.com/team");
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_eq!(
        e.sent(),
        vec![t("Go", "golang.org/x/text", "v0.3.0")],
        "{raw}"
    );
    for n in [
        "corp.example.com/lib",
        "git.internal.example.com/svc",
        "gitlab.example.com/team/lib",
    ] {
        assert_not_queried(&j, n, &raw);
    }
    assert_eq!(code, 1, "{raw}");
}

#[test]
fn go_each_private_env_var_alone_is_enough() {
    for (var, pat, module) in [
        ("GOPRIVATE", "corp.example.com", "corp.example.com/lib"),
        (
            "GONOPROXY",
            "*.internal.example.com",
            "git.internal.example.com/svc",
        ),
        (
            "GONOSUMDB",
            "gitlab.example.com/team",
            "gitlab.example.com/team/lib",
        ),
    ] {
        let mut e = go_env();
        e.env(var, pat);
        e.osv_clean(3);
        let (_code, j, raw) = e.scan();
        assert!(
            e.sent().iter().all(|s| s.1 != module),
            "{var}={pat}: {module} was sent: {raw}"
        );
        assert_not_queried(&j, module, &raw);
    }
}

// ------------------------------------------------- nesting / unsupported

#[test]
fn nested_lockfiles_are_scanned_but_vendored_trees_are_ignored() {
    let e = Env::new();
    let lock = |name: &str| {
        json!({"lockfileVersion": 3, "packages": {
            "": {"name": "x"},
            (format!("node_modules/{name}")): {"version": "1.0.0",
                "resolved": format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")}
        }})
        .to_string()
    };
    e.w("frontend/package-lock.json", &lock("front-dep"));
    for d in [
        "node_modules/x",
        "target/debug/y",
        ".git/z",
        "vendor/v",
        ".venv/lib/w",
    ] {
        e.w(
            &format!("{d}/package-lock.json"),
            &lock(&format!("ignored-{}", d.replace(['/', '.'], "-"))),
        );
    }
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_eq!(e.sent(), vec![t("npm", "front-dep", "1.0.0")], "{raw}");
    assert_status(&j, "front-dep", "clean", &raw);
    assert_eq!(code, 0, "{raw}");
}

#[test]
fn unsupported_lockfiles_are_undetermined_never_clean() {
    for (file, body) in [
        ("Gemfile.lock", "GEM\n  specs:\n    rake (13.0.0)\n"),
        (
            "composer.lock",
            r#"{"packages":[{"name":"a/b","version":"1.0.0"}]}"#,
        ),
    ] {
        let e = Env::new();
        e.w(file, body);
        let (code, j, raw) = e.scan();
        assert!(e.sent().is_empty(), "{file}: {raw}");
        assert_eq!(j["status"], "undetermined", "{file}: {raw}");
        assert!(raw.contains("unsupported"), "{file}: {raw}");
        assert_eq!(code, 1, "{file}: {raw}");
    }
}

#[test]
fn no_lockfile_anywhere_is_not_applicable_exit_zero() {
    let e = Env::new();
    e.w("README.md", "hello\n");
    e.w("src/main.rs", "fn main() {}\n");
    let (code, j, raw) = e.scan();
    assert!(e.sent().is_empty(), "{raw}");
    assert_eq!(j["status"], "not_applicable", "{raw}");
    assert_eq!(code, 0, "{raw}");
}

// ------------------------------------------------------------ unparsable

macro_rules! unparsable {
    ($name:ident, $file:expr, $body:expr) => {
        #[test]
        fn $name() {
            let e = Env::new();
            e.w($file, $body);
            let (code, j, raw) = e.scan();
            assert!(e.sent().is_empty(), "{raw}");
            assert_eq!(j["status"], "undetermined", "{raw}");
            assert_eq!(code, 1, "{raw}");
        }
    };
}

unparsable!(unparsable_cargo_lock, "Cargo.lock", "[[package\nname = ");
unparsable!(
    unparsable_package_lock,
    "package-lock.json",
    "{ not json at all"
);
unparsable!(
    unparsable_pnpm_lock,
    "pnpm-lock.yaml",
    "packages:\n  - [unclosed\n\t: : :\n  'a@1': {{{\n"
);
unparsable!(
    unparsable_yarn_lock,
    "yarn.lock",
    "# yarn lockfile v1\n\nleft-pad@^1:\n  version \"1.0.0\n  resolved {{{{\n"
);
unparsable!(unparsable_poetry_lock, "poetry.lock", "[[package\nname =");
unparsable!(unparsable_uv_lock, "uv.lock", "version = \n[[package\n");
unparsable!(
    unparsable_go_mod,
    "go.mod",
    "module example.com/app\nrequire (\n\tgolang.org/x/text\n"
);
