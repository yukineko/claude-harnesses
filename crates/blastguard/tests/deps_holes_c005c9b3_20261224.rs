#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! B5 deps の穴（want c005c9b3, review R50-3）: profile `[deps] lockfile_only = true` のとき、
//! lockfile を介さずパッケージを取得・実行する経路（npx / dlx / bunx / bun / deno / pipx / uvx /
//! xargs 経由 / update 系）が rule id `deps` で deny されること、lockfile 準拠の経路は通ることを pin。
//!
//! 判断（reversible・測れないので判断で決めたもの。事後確認に載せる）:
//!   - Deny: `npx <pkg>`・`npx -y <pkg>`（任意のレジストリ package を実行）、`pnpm dlx`、`yarn dlx`、
//!     `bunx`、`bun add <pkg>`、`--frozen-lockfile` なしの `bun install`、`deno add`、`deno install <url>`、
//!     `pipx install`、`pipx run`、`uvx`、`xargs npm install` / `xargs -n1 pip install`、
//!     `npm update`、`cargo update`、`go install <mod>@<ver>`。
//!   - Allow: `bun install --frozen-lockfile`、`uv pip install -r requirements.txt`、
//!     `uv sync --frozen` / `--locked`、`pip install -rreqs.txt`、`pip install --requirement=reqs.txt`
//!     （`-r FILE` と同じ扱い。レビューは「現状 -r FILE 扱い」としたので allow を維持）、
//!     `npx --no-install <bin>`（ローカル導入済み bin のみ実行するので allow と判断）。
//!   - profile 無しでは上記のどれも rule `deps` で deny されない（回帰ガード）。
//!
//! 証明しないこと: 列挙外のパッケージマネージャ、deny 理由文の文言、Ask 判定、lockfile の実在や
//! 内容との整合、ネットワーク到達性。

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEPS: &str = "[deps]\nlockfile_only = true\n";

struct Fx {
    tmp: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let fx = Fx {
            tmp: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::create_dir_all(fx.tmp.path().join("tmpdir")).unwrap();
        fx
    }
    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }
    fn profile_dir(&self) -> PathBuf {
        self.home().join(".config/harness/profile")
    }
    fn write_layer(&self, name: &str, body: &str) {
        let d = self.profile_dir();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name), body).unwrap();
    }
    fn repo(&self, name: &str) -> PathBuf {
        let p = self.tmp.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        let st = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&p)
            .status()
            .unwrap();
        assert!(st.success(), "git init failed");
        p
    }
    fn write_repo_layer(&self, cwd: &Path, body: &str) {
        let scope = match harness_core::scope::resolve(cwd) {
            harness_core::verdict::Determination::Known(s) => s,
            _ => panic!("scope unresolved in test"),
        };
        let d = harness_core::scope::scoped_dir(&self.profile_dir().join("repos"), &scope);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("profile.toml"), body).unwrap();
    }
    /// (deny したか, deny の usage rule, stdout)
    fn run_in(&self, cwd: &Path, command: &str) -> (bool, String, String) {
        let usage = self.tmp.path().join("usage");
        let _ = std::fs::remove_dir_all(&usage);
        let p = serde_json::json!({
            "session_id": "b5-deps-lockfile-only",
            "cwd": cwd,
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": command},
        });
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.env_clear()
            .env("HOME", self.home())
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", self.tmp.path().join("tmpdir"))
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDE_PROJECT_DIR", cwd)
            .env("BLASTGUARD_APPROVALS_DIR", self.tmp.path().join("store"))
            .env("HARNESS_USAGE_DIR", &usage)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
        assert!(out.status.success(), "hook exited {:?}", out.status);
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let denied = serde_json::from_str::<serde_json::Value>(stdout.trim())
            .map(|v| v["hookSpecificOutput"]["permissionDecision"] == "deny")
            .unwrap_or(false);
        let mut rule = String::new();
        if let Ok(rd) = std::fs::read_dir(&usage) {
            for e in rd.flatten() {
                if let Ok(t) = std::fs::read_to_string(e.path()) {
                    for l in t.lines() {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
                            if v["name"] == "blastguard" && v["outcome"] == "deny" {
                                rule = v["rule"].as_str().unwrap_or("").to_string();
                            }
                        }
                    }
                }
            }
        }
        (denied, rule, stdout)
    }
    fn run(&self, command: &str) -> (bool, String, String) {
        let cwd = self.tmp.path().join("proj");
        std::fs::create_dir_all(&cwd).unwrap();
        self.run_in(&cwd, command)
    }
}

fn enabled() -> Fx {
    let fx = Fx::new();
    fx.write_layer("baseline.toml", DEPS);
    fx
}

fn assert_deps_denied(fx: &Fx, cmds: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        let (denied, rule, out) = fx.run(c);
        if !denied || rule != "deps" {
            bad.push(format!("{c:?}: denied={denied} rule={rule:?} stdout={out}"));
        }
    }
    assert!(
        bad.is_empty(),
        "rule deps で deny されるべき:\n{}",
        bad.join("\n")
    );
}

fn assert_not_denied(fx: &Fx, cmds: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        let (denied, rule, out) = fx.run(c);
        if denied {
            bad.push(format!("{c:?}: rule={rule:?} stdout={out}"));
        }
    }
    assert!(bad.is_empty(), "deny されるべきでない:\n{}", bad.join("\n"));
}

fn assert_not_deps_denied(fx: &Fx, cmds: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        let (denied, rule, out) = fx.run(c);
        if denied && rule == "deps" {
            bad.push(format!("{c:?}: stdout={out}"));
        }
    }
    assert!(
        bad.is_empty(),
        "deps で deny されるべきでない:\n{}",
        bad.join("\n")
    );
}

#[test]
fn npx_and_dlx_runners_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "npx cowsay hi",
            "npx -y cowsay hi",
            "pnpm dlx cowsay hi",
            "yarn dlx cowsay hi",
            "bunx cowsay hi",
        ],
    );
}

#[test]
fn bun_deno_installs_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "bun add left-pad",
            "bun install",
            "deno add npm:left-pad",
            "deno install https://example.com/x.ts",
        ],
    );
}

#[test]
fn python_tool_runners_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "pipx install cowsay",
            "pipx run cowsay hi",
            "uvx ruff check .",
        ],
    );
}

#[test]
fn xargs_installs_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "echo left-pad | xargs npm install",
            "echo requests | xargs -n1 pip install",
        ],
    );
}

#[test]
fn update_and_go_install_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "npm update",
            "cargo update",
            "go install example.com/tool@v1.2.3",
        ],
    );
}

#[test]
fn lockfile_conformant_forms_are_allowed() {
    assert_not_denied(
        &enabled(),
        &[
            "bun install --frozen-lockfile",
            "uv pip install -r requirements.txt",
            "uv sync --frozen",
            "uv sync --locked",
            "pip install -rreqs.txt",
            "pip install --requirement=reqs.txt",
            "npx --no-install eslint .",
        ],
    );
}

#[test]
fn without_profile_none_is_denied_by_deps() {
    let fx = Fx::new();
    assert_not_deps_denied(
        &fx,
        &[
            "npx cowsay hi",
            "npx -y cowsay hi",
            "pnpm dlx cowsay hi",
            "yarn dlx cowsay hi",
            "bunx cowsay hi",
            "bun add left-pad",
            "bun install",
            "deno add npm:left-pad",
            "deno install https://example.com/x.ts",
            "pipx install cowsay",
            "pipx run cowsay hi",
            "uvx ruff check .",
            "echo left-pad | xargs npm install",
            "echo requests | xargs -n1 pip install",
            "npm update",
            "cargo update",
            "go install example.com/tool@v1.2.3",
        ],
    );
}
