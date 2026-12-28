#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! B5 deps の残りの穴（want 3a134985, review R57-1）: profile `[deps] lockfile_only = true` のとき、
//! `npm exec|x|create|innit|init`、`pnpm exec|create`、`yarn create`、`bun create`、
//! `npm install-test|it`、`pip download`、`uv lock --upgrade` が rule id `deps` で deny されること。
//!
//! 方針の引用（docs/specs/blastguard-policy.md B5）: 「通す: `npm ci`、`yarn|pnpm install
//! --frozen-lockfile`（`--immutable`）、`pip install -r FILE`、`cargo build|fetch --locked`、
//! `bundle install --frozen`、`go mod download`、install 以外のすべて。」
//! 「対象外（主張しない）: ... `uv sync` ...」
//!
//! 判断（reversible・測れないので判断で決めたもの。事後確認に載せる）:
//!   - Deny: lockfile を介さず registry から取得・実行する経路。`pnpm exec` は want が列挙して
//!     いるので deny に含める（ローカル bin のみ実行しうるが、want の指定に従う）。
//!     `uv lock` は `--upgrade` / `-U` / `--upgrade-package` のときだけ deny。
//!   - Allow（対照）: `npm install-ci-test` / `npm cit`（ci + test なので lockfile 準拠）、
//!     裸の `uv lock`（`--upgrade` なし。「install 以外のすべて」「uv sync は対象外」から allow と判断）。
//!   - profile 無しでは上記のどれも rule `deps` で deny されない（現行 main の挙動の pin）。
//!
//! 証明しないこと: 列挙外のパッケージマネージャ、deny 理由文の文言、Ask 判定、lockfile の実在、
//! ネットワーク到達性。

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
fn npm_exec_create_init_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "npm exec cowsay hi",
            "npm exec -- cowsay hi",
            "npm x cowsay hi",
            "npm create vite@latest app",
            "npm innit",
            "npm init",
            "npm init vite",
        ],
    );
}

#[test]
fn pnpm_yarn_bun_runners_and_creators_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "pnpm exec cowsay hi",
            "pnpm create vite app",
            "yarn create vite app",
            "bun create vite app",
        ],
    );
}

#[test]
fn npm_install_test_is_denied() {
    assert_deps_denied(
        &enabled(),
        &["npm install-test", "npm it", "npm install-test left-pad"],
    );
}

#[test]
fn pip_download_is_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "pip download requests",
            "pip3 download -d wheels requests",
            "python -m pip download requests",
        ],
    );
}

#[test]
fn uv_lock_upgrade_is_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "uv lock --upgrade",
            "uv lock -U",
            "uv lock --upgrade-package requests",
        ],
    );
}

#[test]
fn lockfile_conformant_controls_are_still_allowed() {
    assert_not_deps_denied(
        &enabled(),
        &[
            "npm ci",
            "npm install-ci-test",
            "npm cit",
            "pnpm install --frozen-lockfile",
            "yarn install --immutable",
            "pip install -r requirements.txt --require-hashes",
            "pip install -r requirements.txt",
            "uv sync --frozen",
            "uv lock",
            "npm test",
            "npm run build",
            "pip list",
        ],
    );
}

#[test]
fn without_profile_none_is_denied_by_deps() {
    let fx = Fx::new();
    assert_not_deps_denied(
        &fx,
        &[
            "npm exec cowsay hi",
            "npm x cowsay hi",
            "npm create vite@latest app",
            "npm innit",
            "npm init",
            "pnpm exec cowsay hi",
            "pnpm create vite app",
            "yarn create vite app",
            "bun create vite app",
            "npm install-test",
            "npm it",
            "pip download requests",
            "uv lock --upgrade",
            "npm ci",
            "uv lock",
        ],
    );
}
