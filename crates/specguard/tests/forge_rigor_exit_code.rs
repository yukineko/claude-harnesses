#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `specforge draft` は spec(draft) を出さなかったら非0で終わる契約
//! (CLAUDE.md §3: 判定を持つ CLI の fail-open の是正)。
//! rigor 未達 / needs_user / rigor:pass 過大主張 はいずれも専用コード
//! EXIT_RIGOR_SHORTFALL (= 13。既存 2..=12 と重複しない未使用値) で終わり、
//! sentinel は書き draft は書かない。

use std::fs;
use std::path::Path;
use std::process::Command;

/// src/forge/main.rs の EXIT_RIGOR_SHORTFALL。既存定数は 0,2..=12 が使用済み。
const EXIT_RIGOR_SHORTFALL: i32 = 13;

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
    git(repo, &["config", "user.email", "t@example.com"]);
    git(repo, &["config", "user.name", "t"]);
    fs::write(repo.join("README.md"), "seed\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
}

fn write_config(repo: &Path, agent_output: &str) {
    let script = format!("cat >/dev/null; cat <<'FORGE_EOF'\n{agent_output}\nFORGE_EOF");
    let cfg = format!(
        r#"
[project]
name = "Demo"
root = "."

[agent]
command = "bash"
args = ["-c", {script:?}]

[output]
spec_dir = "specs"
sentinel = ".forge-pending"
"#,
    );
    fs::write(repo.join("specforge.toml"), cfg).unwrap();
}

fn forge(repo: &Path, args: &[&str]) -> std::process::Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_specforge")))
        .current_dir(repo)
        .args(["--config", "specforge.toml", "--date", "2026-01-01"])
        .args(args)
        .output()
        .expect("specforge runs")
}

fn run_draft(agent_output: &str) -> (tempfile::TempDir, std::process::Output) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    init_repo(repo);
    write_config(repo, agent_output);
    fs::write(repo.join("req.md"), "要求\n").unwrap();
    let out = forge(repo, &["draft", "--id", "x", "--req", "req.md"]);
    (tmp, out)
}

fn assert_shortfall(tmp: &tempfile::TempDir, out: &std::process::Output) {
    let repo = tmp.path();
    assert_ne!(
        out.status.code(),
        Some(0),
        "spec を出していないのに exit 0 (fail-open). stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(
        out.status.code(),
        Some(EXIT_RIGOR_SHORTFALL),
        "専用コードであること. stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(repo.join(".forge-pending").exists(), "sentinel は書く");
    assert!(!repo.join("specs/x.toml").exists(), "draft は書かない");
}

#[test]
fn rigor_fail_exits_with_shortfall_code() {
    let (tmp, out) = run_draft(
        "閾値が未定義。\n\n<<<SPEC_DRAFT>>>\nrigor: fail\nneeds_user: yes\nsummary: 閾値が canon に未定義",
    );
    assert_shortfall(&tmp, &out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("rigor 未達"), "stdout: {stdout}");
}

#[test]
fn needs_user_with_rigor_pass_exits_with_shortfall_code() {
    let (tmp, out) = run_draft(
        "確認が必要。\n\n<<<SPEC_DRAFT>>>\nrigor: pass\nneeds_user: yes\nsummary: 人間の確認が要る",
    );
    assert_shortfall(&tmp, &out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("rigor 未達"), "stdout: {stdout}");
}

#[test]
fn overclaimed_rigor_pass_exits_with_shortfall_code() {
    let (tmp, out) = run_draft(
        "[[requirement]]\nid = \"R1\"\nstatement = \"なんとなく速くする\"\nacceptance = []\ncanon = []\nfalsifiable = false\n\n<<<SPEC_DRAFT>>>\nrigor: pass\nneeds_user: no\nsummary: over-claim",
    );
    assert_shortfall(&tmp, &out);
}

#[test]
fn clean_rigor_pass_exits_zero_and_writes_draft() {
    let good = "[[requirement]]\nid = \"R1\"\nstatement = \"clamp_score(n) は 0..=100 にクランプする\"\nacceptance = [\"n<0 は 0\", \"n>100 は 100\"]\ncanon = [\"canon/clamp.md\"]\nfalsifiable = true\n\n<<<SPEC_DRAFT>>>\nrigor: pass\nneeds_user: no\nsummary: ok";
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    init_repo(repo);
    write_config(repo, good);
    fs::write(repo.join("req.md"), "要求\n").unwrap();
    let out = forge(
        repo,
        &[
            "draft",
            "--id",
            "x",
            "--req",
            "req.md",
            "--canon",
            "canon/clamp.md",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(repo.join("specs/x.toml").exists(), "draft を書く");
    assert!(!repo.join(".forge-pending").exists(), "sentinel なし");
}
