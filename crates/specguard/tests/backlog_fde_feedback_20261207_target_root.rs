// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 再現テスト (fde-feedback 2026-12-07 指摘2): normalize が target の場所を知らない。
//! ユーザー裁定: `[project].target_root` を足し、normalize のプロンプトと agent の cwd に使う。
//! state dir (`root = "."`) と target (`target_root`) を分け、stub agent が観測した
//! cwd とプロンプトで検証する。現状は未知キーで設定が拒否される/無視されるため落ちる。

use std::fs;
use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) {
    let status = harness_core::git_env::scrub(&mut Command::new("git"))
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?} failed");
}

fn init_repo(repo: &Path) {
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.email", "t@t.t"]);
    git(repo, &["config", "user.name", "t"]);
    git(repo, &["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("README.md"), "seed\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
}

const GOOD_DRAFT: &str = r#"[[requirement]]
id = "R1"
statement = "同一IPから60s内に5回失敗で429"
acceptance = ["5回目まで通る", "6回目は429", "Retry-Afterヘッダ"]
canon = ["docs/auth.md#rate-limit"]
falsifiable = true

<<<SPEC_DRAFT>>>
rigor: pass
needs_user: no
summary: rate-limit を1要求に正規化"#;

struct Observed {
    cwd: String,
    prompt: String,
    target: String,
    stderr: String,
}

/// state dir と target を分け、stub agent に cwd とプロンプトを記録させて draft を走らせる。
fn run_draft() -> Observed {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let target = tmp.path().join("target");
    let obs = tmp.path().join("obs");
    for d in [&state, &target, &obs] {
        fs::create_dir_all(d).unwrap();
    }
    init_repo(&state);
    init_repo(&target);
    let target_abs = fs::canonicalize(&target).unwrap().display().to_string();

    let script = format!(
        "pwd -P > {o}/cwd.txt; cat > {o}/prompt.txt; cat <<'FORGE_EOF'\n{GOOD_DRAFT}\nFORGE_EOF",
        o = obs.display()
    );
    let cfg = format!(
        r#"
[project]
name = "Demo"
root = "."
target_root = {target_abs:?}

[agent]
command = "bash"
args = ["-c", {script:?}]

[output]
spec_dir = "specs"
sentinel = ".forge-pending"
"#
    );
    fs::write(state.join("specforge.toml"), cfg).unwrap();
    fs::write(state.join("req.md"), "ログインを制限したい\n").unwrap();

    let out = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_specforge")))
        .current_dir(&state)
        .args(["--config", "specforge.toml", "--date", "2026-01-01"])
        .args(["draft", "--id", "login", "--req", "req.md"])
        .args(["--canon", "docs/auth.md#rate-limit"])
        .output()
        .expect("specforge runs");
    Observed {
        cwd: fs::read_to_string(obs.join("cwd.txt"))
            .unwrap_or_default()
            .trim()
            .to_string(),
        prompt: fs::read_to_string(obs.join("prompt.txt")).unwrap_or_default(),
        target: target_abs,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

#[test]
#[ignore = "RED(f928c2bd): [project].target_root を無視/拒否し、normalize プロンプトに target の絶対パスが入らない"]
fn normalize_prompt_contains_target_root() {
    let o = run_draft();
    assert!(
        o.prompt.contains(&o.target),
        "normalize prompt must contain target_root {}; prompt={:?}; stderr={}",
        o.target,
        o.prompt,
        o.stderr
    );
}

#[test]
#[ignore = "RED(f928c2bd): [project].target_root を無視/拒否し、normalize agent の cwd が target_root にならない"]
fn normalize_agent_cwd_is_target_root() {
    let o = run_draft();
    assert_eq!(
        o.cwd, o.target,
        "agent must be launched with cwd = target_root; stderr={}",
        o.stderr
    );
}
