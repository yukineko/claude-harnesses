#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! B5 deps の穴（want 5c4cbcf8, review R63-1）: profile `[deps] lockfile_only = true` のとき、
//! `uv pip` 部分文脈で値を取る短 flag `-p`（= --python）・`--python`・`--directory` が verb の前に
//! 来ても（`uv pip -p 3.12 install requests`）verb を見抜いて deny すること。
//! 現状は `3.12` が verb と読まれて allow される。
//!
//! 方針の引用（docs/specs/blastguard-policy.md B5）: 「通す: `npm ci`、`yarn|pnpm install
//! --frozen-lockfile`（`--immutable`）、`pip install -r FILE`、`cargo build|fetch --locked`、
//! `bundle install --frozen`、`go mod download`、install 以外のすべて。」
//! 「対象外（主張しない）: ... `uv sync` ...」（裸の `uv sync` を指す。lockfile 準拠が既定）
//!
//! 判断（reversible・測れないので判断で決めたもの。事後確認に載せる）:
//!   - `uv sync --upgrade` / `-U` は lockfile を越えて再解決するので deny（`uv lock --upgrade` と同じ理由）。
//!     裸の `uv sync`・`uv sync --frozen` は allow のまま。
//!   - 対照: `pip install -r requirements.txt` は現行 B5 規則で「lock」として通る。global flag が
//!     前に付いても同じ（`pip --cache-dir d install -r requirements.txt` は deny されない）。
//!   - profile 無しでは上記のどれも rule `deps` で deny されない。
//!
//! 証明しないこと: 列挙外の global flag、deny 理由文の文言、Ask 判定、lockfile の実在。

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEPS: &str = "[deps]\nlockfile_only = true\n";

struct Fx {
    tmp: tempfile::TempDir,
}

#[allow(dead_code)]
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
fn uv_pip_value_flags_before_verb_are_denied() {
    let fx = enabled();
    assert_deps_denied(
        &fx,
        &[
            "uv pip -p 3.12 install requests",
            "uv pip -p p install x",
            "uv pip --python 3.12 install x",
            "uv pip --python=3.12 install x",
            "uv -p 3.12 pip install x",
            "uv pip --directory d install x",
            "uv --directory d pip -p 3.12 install x",
        ],
    );
}

#[test]
fn controls_are_still_allowed() {
    let fx = enabled();
    assert_not_denied(
        &fx,
        &[
            "uv pip -p 3.12 install -r requirements.txt",
            "uv pip -p 3.12 list",
            "uv pip list",
            "uv pip freeze",
        ],
    );
}

#[test]
fn without_profile_none_is_denied_by_deps() {
    let fx = Fx::new();
    assert_not_deps_denied(
        &fx,
        &[
            "uv pip -p 3.12 install requests",
            "uv pip -p p install x",
            "uv pip --python 3.12 install x",
            "uv pip --python=3.12 install x",
            "uv -p 3.12 pip install x",
            "uv pip --directory d install x",
            "uv --directory d pip -p 3.12 install x",
            "uv pip -p 3.12 install -r requirements.txt",
            "uv pip -p 3.12 list",
        ],
    );
}
