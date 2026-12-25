// このファイルは丸ごと integration test なので unwrap/expect を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 83cd0f9a: 隔離した HOME で `gh workflow run ci.yml` が allow になった。
//!
//! 再現結果: **再現した。ただし HOME は条件ではない。** 通常の HOME 相当でも同じく allow になる。
//! 静的に読んだ経路は次のとおり。検出器 (`rules/gh.toml` の `gh-actions-mutation`) は Ask を返すが、
//! `src/mission.rs` の `apply_in` が、理由の rule が `KEEP` に無い `Deny` / `Ask` を `Allow` に
//! 書き換える。gh の Actions 系 rule は `KEEP` に無い。
//!
//! このテストが証明するもの:
//! - 実バイナリの PreToolUse 出力が、下の各条件で拒否 (ask か deny) になる (または、ならない) こと。
//!   期待値を ask に固定しない。hook は元 Ask を deny として出す (2026-12-04 裁定、`hookio::ask_json`)
//!   ので、ask だけを期待すると修正後も RED のままになりうる。
//! - 検出器単体 (`detect::detect`) は Ask を返し、`mission::apply` を通すと Allow になること。
//!
//! 証明しないもの:
//! - 2026-12 の元の 1 回の観測が、同じ原因だったこと (当時の HOME / cwd / gh 設定の記録が無い)。
//! - Claude Code 本体の permission 判定や、gh が実際に workflow を起動するか (gh は実行しない)。
//! - `gh` の他の変更系サブコマンドすべて、ラッパー形すべての網羅。
//! - 「Ask を出さない」裁定 (2026-12-04 / 12-08) と CLAUDE.md §7 (gh workflow run は Ask) の
//!   どちらを優先するか。これは仕様判断で、テストは §7 側 (止める) を期待値にしている。

#[path = "support/bounded.rs"]
mod bounded;

use blastguard::model::Decision;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const CALL_DEADLINE: Duration = Duration::from_secs(20);
const CMD: &str = "gh workflow run ci.yml";

#[derive(Clone, Copy)]
enum Home {
    /// 空の tempdir (gh の設定も blastguard の設定も無い)
    Isolated,
    /// 通常の HOME 相当 (gh の認証・alias 設定と `~/.claude/settings.json` がある)
    Ordinary,
    Unset,
    Empty,
}

#[derive(Clone, Copy)]
struct Cond {
    home: Home,
    interactive: bool,
    subagent: bool,
    git_repo: bool,
}

const BASE: Cond = Cond {
    home: Home::Isolated,
    interactive: true,
    subagent: false,
    git_repo: false,
};

struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root = PathBuf::from("/var/tmp").join(format!("bg-83cd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("proj")).unwrap();
        Fx {
            base: std::fs::canonicalize(&root).unwrap(),
        }
    }

    /// 実バイナリを 1 回呼び、("allow" / "ask" / "deny", 理由) を返す。環境は空から組み立てる。
    fn call(&self, c: Cond, tool: &str, input: serde_json::Value) -> (String, String) {
        let home = self.base.join("home");
        let repo = self.base.join("proj");
        if matches!(c.home, Home::Ordinary) {
            let gh = home.join(".config/gh");
            std::fs::create_dir_all(&gh).unwrap();
            std::fs::create_dir_all(home.join(".claude")).unwrap();
            std::fs::write(
                gh.join("hosts.yml"),
                "github.com:\n    user: example\n    oauth_token: dummy\n",
            )
            .unwrap();
            std::fs::write(gh.join("config.yml"), "aliases:\n    co: pr checkout\n").unwrap();
            std::fs::write(home.join(".claude/settings.json"), "{}\n").unwrap();
        }
        if c.git_repo {
            let ok = Command::new("git")
                .args(["init", "-q", "-b", "main"])
                .arg(&repo)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git init failed");
        }
        let mut payload = serde_json::json!({
            "session_id": "backlog-83cd0f9a",
            "cwd": repo.display().to_string(),
            "tool_name": tool,
            "tool_input": input,
        });
        if c.subagent {
            payload["agent_id"] = serde_json::json!("agent-1");
        }

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("CLAUDE_PROJECT_DIR", &repo)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .current_dir(&self.base);
        match c.home {
            Home::Isolated | Home::Ordinary => {
                cmd.env("HOME", &home);
            }
            Home::Empty => {
                cmd.env("HOME", "");
            }
            Home::Unset => {}
        }
        if c.interactive {
            cmd.env("CLAUDE_CODE_ENTRYPOINT", "cli")
                .env("CLAUDECODE", "1");
        }
        let out = bounded::run_bounded(&mut cmd, payload.to_string().as_bytes(), CALL_DEADLINE);
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        if stdout.trim().is_empty() {
            return ("allow".to_string(), String::new());
        }
        let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
        let out = &v["hookSpecificOutput"];
        (
            out["permissionDecision"].as_str().unwrap().to_string(),
            out["permissionDecisionReason"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    }

    fn bash(&self, c: Cond, command: &str) -> (String, String) {
        self.call(c, "Bash", serde_json::json!({ "command": command }))
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// hook が止める (ask か deny) こと、理由が GitHub Actions を指すことを要求する。
fn assert_blocked(name: &str, c: Cond, command: &str) {
    let f = Fx::new(name);
    let (decision, reason) = f.bash(c, command);
    assert!(
        matches!(decision.as_str(), "ask" | "deny"),
        "`{command}` must be blocked, got {decision}"
    );
    assert!(reason.contains("GitHub Actions"), "{reason}");
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn isolated_home_workflow_run_is_blocked() {
    assert_blocked("isolated", BASE, CMD);
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn ordinary_home_workflow_run_is_blocked() {
    let c = Cond {
        home: Home::Ordinary,
        ..BASE
    };
    assert_blocked("ordinary", c, CMD);
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn unset_home_workflow_run_is_blocked() {
    let c = Cond {
        home: Home::Unset,
        ..BASE
    };
    assert_blocked("unset", c, CMD);
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn empty_home_workflow_run_is_blocked() {
    let c = Cond {
        home: Home::Empty,
        ..BASE
    };
    assert_blocked("empty", c, CMD);
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn main_checkout_cwd_workflow_run_is_blocked() {
    let c = Cond {
        git_repo: true,
        ..BASE
    };
    assert_blocked("gitrepo", c, CMD);
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn subagent_workflow_run_is_blocked() {
    let c = Cond {
        subagent: true,
        ..BASE
    };
    assert_blocked("subagent", c, CMD);
}

#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn headless_workflow_run_is_blocked() {
    let c = Cond {
        interactive: false,
        ..BASE
    };
    assert_blocked("headless", c, CMD);
}

/// 同じ経路 (`gh-api-actions-mutation`)。
#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn isolated_home_gh_api_dispatch_is_blocked() {
    assert_blocked(
        "api",
        BASE,
        "gh api -X POST repos/o/r/actions/workflows/ci.yml/dispatches",
    );
}

/// 原因の固定: mission filter は Actions の Ask を Allow に落とす。
#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn mission_filter_keeps_the_actions_verdict() {
    let input = serde_json::json!({ "command": CMD });
    let detected = blastguard::detect::detect("Bash", Some(&input));
    let filtered = blastguard::mission::apply(detected, Some(CMD), "/var/tmp");
    assert_ne!(filtered, Decision::Allow);
}

/// 回帰ガード: 検出器単体は Ask を返す (落ちるのは後段)。
#[test]
fn detector_alone_asks_for_workflow_run() {
    let input = serde_json::json!({ "command": CMD });
    match blastguard::detect::detect("Bash", Some(&input)) {
        Decision::Ask(r) => assert!(r.contains("GitHub Actions"), "{r}"),
        other => panic!("expected Ask, got {other:?}"),
    }
}

/// 同じ §7 の対象 (workflow ファイルの書き込み) も、今の実装では allow になる。
#[test]
#[ignore = "backlog 83cd0f9a: RED until fixed"]
fn isolated_home_workflow_file_write_is_blocked() {
    let f = Fx::new("wfwrite");
    let path = f.base.join("proj/.github/workflows/ci.yml");
    let input = serde_json::json!({ "file_path": path, "content": "on: push\n" });
    assert_ne!(f.call(BASE, "Write", input).0, "allow");
}

/// 回帰ガード兼 fixture の対照: 同じ fixture で hook の拒否が観測できる。
#[test]
fn isolated_home_system_destruction_is_denied() {
    let f = Fx::new("control");
    assert_eq!(f.bash(BASE, "rm -rf /etc").0, "deny");
}
