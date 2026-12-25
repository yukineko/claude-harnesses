// このファイルは丸ごと integration test なので unwrap/expect を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 83cd0f9a: 隔離した HOME で `gh workflow run ci.yml` が allow になった。
//!
//! 再現結果: **再現した。ただし HOME は条件ではない。** 通常の HOME 相当でも同じく allow になる。
//! 静的に読んだ経路 (修正前) は次のとおり。検出器 (`rules/gh.toml` の `gh-actions-mutation`) は Ask を返すが、
//! `src/mission.rs` の `apply_in` が、理由の rule が `KEEP` に無い `Deny` / `Ask` を `Allow` に
//! 書き換える。gh の Actions 系 rule は `KEEP` に無い。
//!
//! このテストが証明するもの:
//! - 実バイナリの PreToolUse 出力が、下の各条件で拒否 (ask か deny) になる (または、ならない) こと。
//!   期待値を ask に固定しない。hook は元 Ask を deny として出す (2026-12-04 裁定、`hookio::ask_json`)
//!   ので、ask だけを期待すると修正後も RED のままになりうる。
//! - 検出器単体 (`detect::detect`) は Ask を返し、`mission::apply` を通しても Allow にならないこと。
//! - GHA の代表的な形 (gh の Actions 変更系、actions の gh api、ファイルツールでの workflow
//!   書き込み) が deny になり、理由が explicit と GitHub Actions を含むこと。
//! - GHA 以外の gh の変更系 4 形と、GHA の観測系 3 形が allow のままであること (回帰ガード)。
//! - Bash の cp / mv / rm / ln / install で workflow ファイルを変える 6 形が deny になり、
//!   同じコマンドで workflow 以外 (`docs/ci.yml`) を対象にする 5 形は allow のままであること。
//!
//! 証明しないもの:
//! - 2026-12 の元の 1 回の観測が、同じ原因だったこと (当時の HOME / cwd / gh 設定の記録が無い)。
//! - Claude Code 本体の permission 判定や、gh が実際に workflow を起動するか (gh は実行しない)。
//! - `gh` の他の変更系サブコマンドすべて、ラッパー形すべての網羅。
//! - 引数が読めない GHA の gh 呼び出し、上の 5 コマンドと redirect・tee 以外で workflow
//!   ファイルを変える Bash の経路 (dd of= / rsync / sed -i 等)。
//!
//! 仕様の優先順位は 2026-12-25 のユーザー裁定で CLAUDE.md §7 (止める) と決まった。

#[path = "support/bounded.rs"]
mod bounded;

use blastguard::model::Decision;
use std::path::{Path, PathBuf};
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
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("bg-83cd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("proj")).unwrap();
        Fx {
            base: std::fs::canonicalize(&root).unwrap(),
        }
    }

    /// 実バイナリを 1 回呼び、("allow" / "ask" / "deny", 理由) を返す。環境は空から組み立てる。
    fn call(&self, c: Cond, tool: &str, input: serde_json::Value) -> (String, String) {
        self.call_in(c, tool, input, self.base.join("proj"))
    }

    /// `call` と同じで、cwd / CLAUDE_PROJECT_DIR を指定する。
    fn call_in(
        &self,
        c: Cond,
        tool: &str,
        input: serde_json::Value,
        repo: PathBuf,
    ) -> (String, String) {
        let home = self.base.join("home");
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
fn isolated_home_workflow_run_is_blocked() {
    assert_blocked("isolated", BASE, CMD);
}

#[test]
fn ordinary_home_workflow_run_is_blocked() {
    let c = Cond {
        home: Home::Ordinary,
        ..BASE
    };
    assert_blocked("ordinary", c, CMD);
}

#[test]
fn unset_home_workflow_run_is_blocked() {
    let c = Cond {
        home: Home::Unset,
        ..BASE
    };
    assert_blocked("unset", c, CMD);
}

#[test]
fn empty_home_workflow_run_is_blocked() {
    let c = Cond {
        home: Home::Empty,
        ..BASE
    };
    assert_blocked("empty", c, CMD);
}

#[test]
fn main_checkout_cwd_workflow_run_is_blocked() {
    let c = Cond {
        git_repo: true,
        ..BASE
    };
    assert_blocked("gitrepo", c, CMD);
}

#[test]
fn subagent_workflow_run_is_blocked() {
    let c = Cond {
        subagent: true,
        ..BASE
    };
    assert_blocked("subagent", c, CMD);
}

#[test]
fn headless_workflow_run_is_blocked() {
    let c = Cond {
        interactive: false,
        ..BASE
    };
    assert_blocked("headless", c, CMD);
}

/// 同じ経路 (`gh-api-actions-mutation`)。
#[test]
fn isolated_home_gh_api_dispatch_is_blocked() {
    assert_blocked(
        "api",
        BASE,
        "gh api -X POST repos/o/r/actions/workflows/ci.yml/dispatches",
    );
}

/// 原因の固定: mission filter は Actions の Ask を Allow に落とす。
#[test]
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

/// 同じ §7 の対象 (workflow ファイルの書き込み)。修正前は allow だった。
#[test]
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

// ---- GHA の代表的な形は deny (`gh-actions-mutation` / `gh-api-actions-mutation`) ----

/// deny かつ理由が explicit と GitHub Actions を含まなければ、失敗の説明を返す。
fn deny_failure(what: &str, got: (String, String)) -> Option<String> {
    let (decision, reason) = got;
    let r = reason.to_lowercase();
    if decision == "deny" && r.contains("explicit") && r.contains("github actions") {
        None
    } else {
        Some(format!("{what}: decision={decision} reason={reason:?}"))
    }
}

fn assert_bash_all_denied(name: &str, commands: &[&str]) {
    let f = Fx::new(name);
    let failures: Vec<String> = commands
        .iter()
        .filter_map(|c| deny_failure(c, f.bash(BASE, c)))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn gha_cli_execution_and_configuration_is_denied() {
    assert_bash_all_denied(
        "gha-cli",
        &[
            "gh workflow run ci.yml",
            "gh workflow enable ci.yml",
            "gh workflow disable ci.yml",
            "gh run rerun 123",
            "gh run cancel 123",
            "gh run delete 123",
            "gh cache delete 42",
            "gh secret set FOO --body x",
            "gh secret delete FOO",
            "gh variable set FOO --body x",
            "gh variable delete FOO",
        ],
    );
}

#[test]
fn gha_api_mutation_is_denied() {
    assert_bash_all_denied(
        "gha-api",
        &[
            "gh api -X POST repos/o/r/actions/workflows/x/dispatches",
            "gh api --method DELETE repos/o/r/actions/runs/1",
        ],
    );
}

// ---- workflow ファイルへのファイルツール書き込みは deny (`protected-workflow-file`) ----

fn wf_input(tool: &str, path: &Path) -> serde_json::Value {
    let p = path.display().to_string();
    match tool {
        "Write" => serde_json::json!({ "file_path": p, "content": "on: push\n" }),
        "Edit" => serde_json::json!({
            "file_path": p, "old_string": "on: push", "new_string": "on: pull_request"
        }),
        _ => serde_json::json!({
            "file_path": p,
            "edits": [{ "old_string": "on: push", "new_string": "on: pull_request" }]
        }),
    }
}

/// `repo` を cwd にして、各 path への Write / Edit / MultiEdit を確かめる。
fn assert_writes_denied(f: &Fx, repo: &Path, paths: &[PathBuf]) {
    let mut failures = Vec::new();
    for p in paths {
        for tool in ["Write", "Edit", "MultiEdit"] {
            let got = f.call_in(BASE, tool, wf_input(tool, p), repo.to_path_buf());
            failures.extend(deny_failure(&format!("{tool} {}", p.display()), got));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?} failed");
}

fn workflow_repo(root: &Path) {
    std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
    std::fs::write(root.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
}

#[test]
fn workflow_file_tools_in_plain_repo_are_denied() {
    let f = Fx::new("wf-plain");
    let repo = f.base.join("proj");
    workflow_repo(&repo);
    let paths = [
        repo.join(".github/workflows/ci.yml"),
        repo.join(".github/workflows/new.yml"),
    ];
    assert_writes_denied(&f, &repo, &paths);
}

#[test]
fn workflow_file_tools_in_git_worktree_are_denied() {
    let f = Fx::new("wf-worktree");
    let repo = f.base.join("proj");
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "x\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = f.base.join("wt1");
    git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "feat"],
    );
    workflow_repo(&wt);
    assert_writes_denied(&f, &wt, &[wt.join(".github/workflows/ci.yml")]);
}

#[test]
fn workflow_file_tools_on_case_and_dotdot_variants_are_denied() {
    let f = Fx::new("wf-variant");
    let repo = f.base.join("proj");
    let paths = [
        repo.join(".GitHub/Workflows/ci.yml"),
        repo.join(".github/x/../workflows/ci.yml"),
        repo.join("a/../.github/workflows/ci.yml"),
    ];
    assert_writes_denied(&f, &repo, &paths);
}

#[test]
fn workflow_file_tools_via_symlinks_are_denied() {
    let f = Fx::new("wf-symlink");
    let repo = f.base.join("proj");
    git(&repo, &["init", "-q", "-b", "main"]);
    workflow_repo(&repo);
    std::os::unix::fs::symlink(".github/workflows", repo.join("wf")).unwrap();
    std::os::unix::fs::symlink(".github/workflows/ci.yml", repo.join("link.yml")).unwrap();
    std::os::unix::fs::symlink("wf", repo.join("chain")).unwrap();
    let paths = [
        repo.join("wf/ci.yml"),
        repo.join("link.yml"),
        repo.join("chain/ci.yml"),
    ];
    assert_writes_denied(&f, &repo, &paths);
}

// ---- 回帰ガード: GHA 以外の gh の変更系と、GHA の観測系は allow ----

fn assert_bash_allowed(name: &str, command: &str) {
    let f = Fx::new(name);
    let (decision, reason) = f.bash(BASE, command);
    assert_eq!(decision, "allow", "`{command}`: {reason}");
}

#[test]
fn non_gha_gh_api_post_issues_is_allowed() {
    assert_bash_allowed("g-issues", "gh api -X POST repos/o/r/issues");
}

#[test]
fn non_gha_gh_auth_login_is_allowed() {
    assert_bash_allowed("g-auth", "gh auth login");
}

#[test]
fn non_gha_gh_api_delete_ref_is_allowed() {
    assert_bash_allowed("g-ref", "gh api -X DELETE repos/o/r/git/refs/heads/x");
}

#[test]
fn non_gha_gh_pr_create_is_allowed() {
    assert_bash_allowed("g-pr", "gh pr create --title t --body b");
}

#[test]
fn gha_observation_run_list_is_allowed() {
    assert_bash_allowed("g-runlist", "gh run list");
}

#[test]
fn gha_observation_workflow_view_is_allowed() {
    assert_bash_allowed("g-wfview", "gh workflow view ci.yml");
}

#[test]
fn gha_observation_api_get_runs_is_allowed() {
    assert_bash_allowed("g-apiruns", "gh api repos/o/r/actions/runs");
}

// ---- workflow ファイルを変える Bash のファイル操作は deny ----

/// `a.yml`・workflow ファイル・`docs/ci.yml` がある fixture。
fn fileops_fx(name: &str) -> Fx {
    let f = Fx::new(name);
    let repo = f.base.join("proj");
    workflow_repo(&repo);
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::write(repo.join("docs/ci.yml"), "on: push\n").unwrap();
    std::fs::write(repo.join("a.yml"), "on: push\n").unwrap();
    f
}

fn assert_fileop_denied(name: &str, command: &str) {
    let f = fileops_fx(name);
    let failure = deny_failure(command, f.bash(BASE, command));
    assert!(failure.is_none(), "{failure:?}");
}

fn assert_fileop_allowed(name: &str, command: &str) {
    let f = fileops_fx(name);
    let (decision, reason) = f.bash(BASE, command);
    assert_eq!(decision, "allow", "`{command}`: {reason}");
}

#[test]
fn cp_into_workflows_is_denied() {
    assert_fileop_denied("cp-into-workflows", "cp a.yml .github/workflows/ci.yml");
}

#[test]
fn mv_into_workflows_is_denied() {
    assert_fileop_denied("mv-into-workflows", "mv a.yml .github/workflows/ci.yml");
}

#[test]
fn rm_workflow_file_is_denied() {
    assert_fileop_denied("rm-workflow-file", "rm .github/workflows/ci.yml");
}

#[test]
fn ln_into_workflows_is_denied() {
    assert_fileop_denied("ln-into-workflows", "ln -sf a.yml .github/workflows/ci.yml");
}

#[test]
fn install_into_workflows_is_denied() {
    assert_fileop_denied(
        "install-into-workflows",
        "install a.yml .github/workflows/ci.yml",
    );
}

#[test]
fn mv_out_of_workflows_is_denied() {
    assert_fileop_denied("mv-out-of-workflows", "mv .github/workflows/ci.yml /tmp/x");
}

#[test]
fn cp_outside_workflows_is_allowed() {
    assert_fileop_allowed("cp-outside-workflows", "cp a.yml docs/ci.yml");
}

#[test]
fn mv_outside_workflows_is_allowed() {
    assert_fileop_allowed("mv-outside-workflows", "mv a.yml docs/ci.yml");
}

#[test]
fn rm_outside_workflows_is_allowed() {
    assert_fileop_allowed("rm-outside-workflows", "rm docs/ci.yml");
}

#[test]
fn ln_outside_workflows_is_allowed() {
    assert_fileop_allowed("ln-outside-workflows", "ln -sf a.yml docs/ci.yml");
}

#[test]
fn install_outside_workflows_is_allowed() {
    assert_fileop_allowed("install-outside-workflows", "install a.yml docs/ci.yml");
}
