//! P2 egress-gap RED tests (independent author). Same seams as
//! `deps_p2_lockfiles.rs`: HOME-isolated state dir, file:// OSV fixture, and
//! `~/.hostaudit/last-osv-query.json` as "what left the machine".
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]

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

fn assert_nothing_sent_and_undetermined(e: &Env, code: i32, j: &Value, raw: &str, what: &str) {
    assert!(
        e.sent().is_empty(),
        "{what}: no pin may reach OSV when the index is not provably public: sent {:?}: {raw}",
        e.sent()
    );
    assert_eq!(
        j["status"], "undetermined",
        "{what}: scan must be undetermined: {raw}"
    );
    assert_eq!(code, 1, "{what}: exit code must be 1: {raw}");
}

// 1. attached -i option
#[test]
fn requirements_attached_short_i_option_blocks_egress() {
    let e = Env::new();
    e.w(
        "requirements.txt",
        "-ihttps://corp.example/simple\ninternalpkg==1.0.0\n",
    );
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_nothing_sent_and_undetermined(&e, code, &j, &raw, "-ihttps://... attached");
    assert_status(&j, "internalpkg", "undetermined", &raw);
}

#[test]
fn requirements_index_url_equals_form_blocks_egress_control() {
    let e = Env::new();
    e.w(
        "requirements.txt",
        "--index-url=https://corp.example/simple\ninternalpkg==1.0.0\n",
    );
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_nothing_sent_and_undetermined(&e, code, &j, &raw, "--index-url=... attached");
}

// 2. pip config locations
fn pip_cfg_case(what: &str, setup: impl FnOnce(&mut Env)) {
    let mut e = Env::new();
    setup(&mut e);
    e.w("requirements.txt", "internalpkg==1.0.0\n");
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    assert_nothing_sent_and_undetermined(&e, code, &j, &raw, what);
    assert_status(&j, "internalpkg", "undetermined", &raw);
}

const PIP_PRIVATE: &str = "[global]\nindex-url = https://corp.example/simple\n";

#[test]
fn pip_conf_in_macos_application_support_blocks_egress() {
    pip_cfg_case("HOME/Library/Application Support/pip/pip.conf", |e| {
        let d = e.root.join("home/Library/Application Support/pip");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("pip.conf"), PIP_PRIVATE).unwrap();
    });
}

#[test]
fn pip_config_file_env_blocks_egress() {
    pip_cfg_case("PIP_CONFIG_FILE", |e| {
        let f = e.root.join("custom-pip.conf");
        fs::write(&f, PIP_PRIVATE).unwrap();
        e.env("PIP_CONFIG_FILE", f.to_str().unwrap());
    });
}

#[test]
fn pip_conf_under_xdg_config_home_blocks_egress() {
    pip_cfg_case("XDG_CONFIG_HOME/pip/pip.conf", |e| {
        let x = e.root.join("xdg");
        fs::create_dir_all(x.join("pip")).unwrap();
        fs::write(x.join("pip/pip.conf"), PIP_PRIVATE).unwrap();
        e.env("XDG_CONFIG_HOME", x.to_str().unwrap());
    });
}

// 3. symlinked lockfile
#[test]
fn symlinked_only_lockfile_is_not_silently_not_applicable() {
    let e = Env::new();
    let real = e.root.join("elsewhere");
    fs::create_dir_all(&real).unwrap();
    fs::write(
        real.join("Cargo.lock"),
        cargo_lock(&[cpkg("dep", "1.0.0", Some(CRATES_IO))]),
    )
    .unwrap();
    std::os::unix::fs::symlink(real.join("Cargo.lock"), e.repo().join("Cargo.lock")).unwrap();
    e.osv_clean(1);
    let (code, j, raw) = e.scan();
    let na = j["status"] == "not_applicable";
    assert!(
        !(na && code == 0),
        "a repo whose only lockfile is a symlink must be undetermined (exit 1) or scanned, never not_applicable with exit 0: code={code} {raw}"
    );
}

// 4. pnpm link: outside the workspace
#[test]
fn pnpm_link_outside_workspace_globs_is_not_a_workspace_member() {
    let e = Env::new();
    e.w(
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      other:\n        specifier: link:../other\n        version: link:../other\n\npackages: {}\n\nsnapshots: {}\n",
    );
    e.w("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    e.osv_clean(0);
    let (code, j, raw) = e.scan();
    assert_status(&j, "other", "undetermined", &raw);
    assert_eq!(
        code, 1,
        "link: outside workspace globs must make the scan undetermined: {raw}"
    );
}

// 5. uv.lock with unreadable/unparsable pyproject
fn uv_pyproject_case(what: &str, setup: impl FnOnce(&Env)) {
    let e = Env::new();
    setup(&e);
    e.w(
        "uv.lock",
        "version = 1\n\n[[package]]\nname = \"myapp\"\nversion = \"0.1.0\"\nsource = { editable = \".\" }\n",
    );
    e.osv_clean(0);
    let (code, j, raw) = e.scan();
    assert_status(&j, "myapp", "undetermined", &raw);
    let reason = finding(&j, "myapp")["reason"]
        .as_str()
        .unwrap_or("")
        .to_lowercase();
    assert!(
        reason.contains("pyproject"),
        "{what}: reason {reason:?} must name the pyproject read/parse failure: {raw}"
    );
    assert_eq!(code, 1, "{what}: exit code must be 1: {raw}");
}

#[test]
fn uv_lock_with_unparsable_pyproject_names_pyproject_in_reason() {
    uv_pyproject_case("unparsable", |e| {
        e.w("pyproject.toml", "[project\nname = \n")
    });
}

#[test]
fn uv_lock_with_unreadable_pyproject_names_pyproject_in_reason() {
    uv_pyproject_case("unreadable (directory)", |e| {
        fs::create_dir_all(e.repo().join("pyproject.toml")).unwrap();
    });
}

// ===================== round 2 =====================

fn req_case(what: &str, setup: impl FnOnce(&mut Env)) {
    let mut e = Env::new();
    setup(&mut e);
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert!(
        e.sent().is_empty(),
        "{what}: no pin from any scanned requirements file may reach OSV: sent {:?}: {raw}",
        e.sent()
    );
    assert_eq!(
        j["status"], "undetermined",
        "{what}: scan must be undetermined: {raw}"
    );
    assert_eq!(code, 1, "{what}: exit code must be 1: {raw}");
}

#[test]
fn requirements_r_include_with_extra_index_blocks_egress() {
    req_case("-r requirements-dev.txt with extra-index", |e| {
        e.w(
            "requirements.txt",
            "-r requirements-dev.txt\ninternalpkg==1.0.0\n",
        );
        e.w(
            "requirements-dev.txt",
            "--extra-index-url https://corp.example/simple\ndevpkg==2.0.0\n",
        );
    });
}

#[test]
fn requirements_r_include_outside_repo_blocks_egress() {
    req_case("-r ../outside.txt", |e| {
        e.w(
            "requirements.txt",
            "-r ../outside.txt\ninternalpkg==1.0.0\n",
        );
        fs::write(
            e.root.join("outside.txt"),
            "--extra-index-url https://corp.example/simple\n",
        )
        .unwrap();
    });
}

#[test]
fn requirements_c_constraints_with_index_option_blocks_egress() {
    req_case("-c constraints.txt with index option", |e| {
        e.w(
            "requirements.txt",
            "-c constraints.txt\ninternalpkg==1.0.0\n",
        );
        e.w(
            "constraints.txt",
            "--index-url https://corp.example/simple\n",
        );
    });
}

#[test]
fn pip_and_uv_index_affecting_env_vars_block_egress() {
    for (var, val) in [
        ("PIP_FIND_LINKS", "https://corp.example/wheels"),
        ("UV_FIND_LINKS", "https://corp.example/wheels"),
        ("PIP_NO_INDEX", "1"),
    ] {
        req_case(var, |e| {
            e.w("requirements.txt", "internalpkg==1.0.0\n");
            e.env(var, val);
        });
    }
}

#[test]
fn pip_conf_under_xdg_config_dirs_blocks_egress() {
    pip_cfg_case("XDG_CONFIG_DIRS/pip/pip.conf", |e| {
        let x = e.root.join("xdgdirs");
        fs::create_dir_all(x.join("pip")).unwrap();
        fs::write(x.join("pip/pip.conf"), PIP_PRIVATE).unwrap();
        e.env("XDG_CONFIG_DIRS", x.to_str().unwrap());
    });
}

#[test]
fn pip_conf_under_xdg_data_home_blocks_egress() {
    pip_cfg_case("XDG_DATA_HOME/pip/pip.conf", |e| {
        let x = e.root.join("xdgdata");
        fs::create_dir_all(x.join("pip")).unwrap();
        fs::write(x.join("pip/pip.conf"), PIP_PRIVATE).unwrap();
        e.env("XDG_DATA_HOME", x.to_str().unwrap());
    });
}

#[test]
fn pip_conf_in_virtual_env_blocks_egress() {
    pip_cfg_case("VIRTUAL_ENV/pip.conf", |e| {
        let x = e.root.join("venv");
        fs::create_dir_all(&x).unwrap();
        fs::write(x.join("pip.conf"), PIP_PRIVATE).unwrap();
        e.env("VIRTUAL_ENV", x.to_str().unwrap());
    });
}

fn pnpm_importers_lock(importers: &str) -> String {
    format!(
        "lockfileVersion: '9.0'\n\nimporters:\n\n{importers}\npackages: {{}}\n\nsnapshots: {{}}\n"
    )
}

fn pnpm_member(e: &Env, dir: &str, name: &str) {
    e.w(
        &format!("{dir}/package.json"),
        &format!("{{\"name\":\"{name}\",\"version\":\"1.0.0\"}}"),
    );
}

#[test]
fn pnpm_link_resolves_relative_to_importer_not_workspace_root() {
    let e = Env::new();
    e.w(
        "pnpm-lock.yaml",
        &pnpm_importers_lock(
            "  tools/x:\n    dependencies:\n      evil:\n        specifier: link:packages/evil\n        version: link:packages/evil\n",
        ),
    );
    e.w("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    pnpm_member(&e, "packages/evil", "evil");
    e.osv_clean(0);
    let (_code, j, raw) = e.scan();
    assert_ne!(
        finding(&j, "evil")["status"],
        "not_applicable",
        "tools/x link:packages/evil resolves to tools/x/packages/evil, which is not a member, so must not be not_applicable: {raw}"
    );
}

#[test]
fn pnpm_sibling_link_via_dotdot_is_workspace_member() {
    let e = Env::new();
    e.w(
        "pnpm-lock.yaml",
        &pnpm_importers_lock(
            "  packages/a:\n    dependencies:\n      b:\n        specifier: workspace:*\n        version: link:../b\n\n  packages/b: {}\n",
        ),
    );
    e.w("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    pnpm_member(&e, "packages/a", "a");
    pnpm_member(&e, "packages/b", "b");
    e.osv_clean(0);
    let (_code, j, raw) = e.scan();
    assert_status(&j, "b", "not_applicable", &raw);
}

#[test]
fn pnpm_negation_before_inclusion_still_excludes_private() {
    let e = Env::new();
    e.w(
        "pnpm-lock.yaml",
        &pnpm_importers_lock(
            "  .:\n    dependencies:\n      priv:\n        specifier: link:packages/private\n        version: link:packages/private\n",
        ),
    );
    e.w(
        "pnpm-workspace.yaml",
        "packages:\n  - '!packages/private'\n  - 'packages/*'\n",
    );
    pnpm_member(&e, "packages/private", "priv");
    e.osv_clean(0);
    let (_code, j, raw) = e.scan();
    assert_ne!(
        finding(&j, "priv")["status"],
        "not_applicable",
        "negated packages/private listed before packages/* is still excluded, so a link to it must not be not_applicable: {raw}"
    );
}

#[test]
fn plain_requirements_with_only_pins_sends_nothing() {
    let e = Env::new();
    e.w("requirements.txt", "a==1.0\nb==2.0\n");
    e.osv_clean(2);
    let (code, j, raw) = e.scan();
    assert!(
        e.sent().is_empty(),
        "user ruling 2026-12-06: requirements pins are never sent, even with no config or env: sent {:?}: {raw}",
        e.sent()
    );
    assert_status(&j, "a", "undetermined", &raw);
    assert_status(&j, "b", "undetermined", &raw);
    assert_eq!(
        code, 1,
        "user ruling 2026-12-06: undetermined requirements make the scan exit 1: {raw}"
    );
}
