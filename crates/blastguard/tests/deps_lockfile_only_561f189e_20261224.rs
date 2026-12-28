#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 波 2 B5（依存導入 lockfile 準拠, want 561f189e）: docs/DESIGN-client-delivery.md B5
//! 「依存導入: npm/pip/cargo/gem 等の install を、lockfile 準拠以外 Deny」。
//! ユーザー裁定 2026-12-24（B3 と同じ凍結の例外で blastguard に実装）。profile 層に
//! `[deps]\nlockfile_only = true` がある案件だけで、lockfile を更新・迂回しうる install を
//! deny（rule id `deps`）する。
//!
//! 層・合成は B3/B4 と同じ（baseline / user / repo）。締める方向のみ: どの層が true にしても有効。
//! 層が壊れている（Undetermined）ときはこの install 系コマンドだけ deny（B3/B4 と同じ）。
//!
//! 判断（reversible・測れないので判断で決めたもの。報告で事後確認に載せる）:
//!   - キーは新しい `[deps]` テーブルの `lockfile_only = true`（`[egress]` と同形）。
//!   - Deny: npm install/i/add <pkg>、裸の `npm install`（lockfile を更新しうる。`ci` か
//!     `--frozen-lockfile`/`--immutable` のみ可）、yarn add、pnpm add、pip install <pkg>、
//!     pip install -e <path>（ローカル editable でも依存を解決・導入するので Deny を pin）、
//!     uv add、poetry add、cargo add、cargo install <crate>、gem install、bundle add、go get <mod>。
//!   - パッケージ引数が `$VAR` で決定不能な install は Deny。
//!   - Allow: npm ci、yarn/pnpm install --frozen-lockfile、pip install -r <file>
//!     （裁定文「pip install -r の lock」。`--require-hashes` 有無は pin しない）、
//!     cargo build --locked、cargo fetch --locked、bundle install --frozen、go mod download。
//!
//! 証明しないこと: 列挙外のパッケージマネージャ、`bash -c`/`xargs`/サブシェルを跨ぐ解析、
//! deny 理由文の文言、Ask 判定、lockfile の実在や内容との整合、ネットワーク到達性、
//! repo 層の symlink/worktree 経由の解決。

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

#[test]
fn js_package_installs_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "npm install left-pad",
            "npm i left-pad",
            "npm add left-pad",
            "yarn add left-pad",
            "pnpm add left-pad",
        ],
    );
}

#[test]
fn python_package_installs_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "pip install requests",
            "pip3 install requests==2.0",
            "uv add requests",
            "poetry add requests",
        ],
    );
}

#[test]
fn pip_editable_local_install_is_denied() {
    assert_deps_denied(&enabled(), &["pip install -e ."]);
}

#[test]
fn rust_go_ruby_package_installs_are_denied() {
    assert_deps_denied(
        &enabled(),
        &[
            "cargo add serde",
            "cargo install ripgrep",
            "gem install rails",
            "bundle add rails",
            "go get github.com/x/y",
        ],
    );
}

#[test]
fn bare_npm_install_is_denied_because_it_can_rewrite_the_lockfile() {
    assert_deps_denied(&enabled(), &["npm install"]);
}

#[test]
fn install_with_undeterminable_package_is_denied() {
    assert_deps_denied(
        &enabled(),
        &["npm install $PKG", "pip install $PKG", "cargo add $CRATE"],
    );
}

#[test]
fn one_install_in_a_compound_command_denies() {
    assert_deps_denied(
        &enabled(),
        &["cargo build --locked && npm install left-pad"],
    );
}

#[test]
fn lockfile_conformant_installs_pass() {
    assert_not_denied(
        &enabled(),
        &[
            "npm ci",
            "yarn install --frozen-lockfile",
            "pnpm install --frozen-lockfile",
            "pip install -r requirements.txt",
            "pip install -r requirements.txt --require-hashes",
            "cargo build --locked",
            "cargo fetch --locked",
            "bundle install --frozen",
            "go mod download",
        ],
    );
}

#[test]
fn non_install_commands_are_unaffected_when_deps_is_set() {
    assert_not_denied(&enabled(), &["ls", "cargo test", "npm test", "git status"]);
}

#[test]
fn without_deps_profile_behaviour_is_unchanged() {
    for fx in [Fx::new(), {
        let fx = Fx::new();
        fx.write_layer("baseline.toml", "deny = [\"secrets\"]\n");
        fx
    }] {
        for c in [
            "npm install left-pad",
            "pip install requests",
            "cargo add serde",
        ] {
            let (_, rule, out) = fx.run(c);
            assert_ne!(
                rule, "deps",
                "deps 無指定では deps rule は出ない ({c}): {out}"
            );
        }
    }
}

#[test]
fn any_layer_enabling_deps_enables_it_and_false_does_not_loosen() {
    // user 層だけ有効
    let fx = Fx::new();
    fx.write_layer("user.toml", DEPS);
    assert_deps_denied(&fx, &["npm install left-pad"]);
    // repo 層だけ有効
    let fx = Fx::new();
    let cwd = fx.repo("proj");
    fx.write_repo_layer(&cwd, DEPS);
    let (denied, rule, out) = fx.run_in(&cwd, "pip install requests");
    assert!(denied && rule == "deps", "repo 層でも有効: {out}");
    // baseline 有効 + repo が false でも緩まない
    let fx = Fx::new();
    fx.write_layer("baseline.toml", DEPS);
    let cwd = fx.repo("proj2");
    fx.write_repo_layer(&cwd, "[deps]\nlockfile_only = false\n");
    let (denied, rule, out) = fx.run_in(&cwd, "npm install left-pad");
    assert!(
        denied && rule == "deps",
        "repo は baseline を緩められない: {out}"
    );
}

#[test]
fn broken_layer_denies_only_install_commands() {
    for (name, body) in [
        ("invalid toml", "[deps\nlockfile_only = ["),
        ("wrong type", "[deps]\nlockfile_only = \"yes\"\n"),
    ] {
        let fx = Fx::new();
        fx.write_layer("user.toml", body);
        let (denied, rule, out) = fx.run("npm install left-pad");
        assert!(
            denied && !rule.is_empty() && rule != "unknown",
            "{name}: install は deny: {out}"
        );
        assert_not_denied(&fx, &["ls", "cargo test"]);
    }
}
