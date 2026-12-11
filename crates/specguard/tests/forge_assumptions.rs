#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! N1 仮定モード: 仕様の穴は `[[assumption]]` として記録して進む契約。
//! reversible 必須 / 不可逆は blocking 必須 / 空 statement・basis は違反(sentinel + exit 13)。
//! blocking な仮定を含む draft は書かれ、stdout に件数を出す。

use std::fs;
use std::path::Path;
use std::process::Command;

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

const REQ: &str = "[[requirement]]\nid = \"R1\"\nstatement = \"設定画面の入力欄は 20 文字までに制限する\"\nacceptance = [\"21 文字目は入力されない\"]\ncanon = [\"canon/ui.md\"]\nfalsifiable = true\n";
const TAIL: &str = "\n<<<SPEC_DRAFT>>>\nrigor: pass\nneeds_user: no\nsummary: ok";

fn assumption(fields: &str) -> String {
    format!("{REQ}\n[[assumption]]\n{fields}\n{TAIL}")
}

fn run(agent_output: &str, extra: &[&str]) -> (tempfile::TempDir, std::process::Output) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    init_repo(repo);
    write_config(repo, agent_output);
    fs::write(repo.join("req.md"), "要求\n").unwrap();
    let mut args = vec![
        "draft",
        "--id",
        "x",
        "--req",
        "req.md",
        "--canon",
        "canon/ui.md",
    ];
    args.extend_from_slice(extra);
    let out = forge(repo, &args);
    (tmp, out)
}

fn assert_violation(tmp: &tempfile::TempDir, out: &std::process::Output) {
    assert_eq!(
        out.status.code(),
        Some(EXIT_RIGOR_SHORTFALL),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        tmp.path().join(".forge-pending").exists(),
        "sentinel を上げる"
    );
    assert!(
        !tmp.path().join("specs/x.toml").exists(),
        "draft を書かない"
    );
}

#[test]
fn reversible_assumption_is_written_verbatim_exit_zero() {
    let body = assumption("id = \"A1\"\nstatement = \"超過入力は切り捨てる\"\nbasis = \"決定文書に超過時の挙動の記載が無い\"\nreversible = true");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let toml = fs::read_to_string(tmp.path().join("specs/x.toml")).unwrap();
    assert!(toml.contains("[[assumption]]"), "toml: {toml}");
    assert!(toml.contains("超過入力は切り捨てる"), "toml: {toml}");
    assert!(
        toml.contains("決定文書に超過時の挙動の記載が無い"),
        "toml: {toml}"
    );
    assert!(!tmp.path().join(".forge-pending").exists());
}

#[test]
fn blocking_assumption_writes_draft_and_reports_count() {
    let body = assumption("id = \"A1\"\nstatement = \"文字数は UTF-16 単位で数える\"\nbasis = \"外部仕様に定義がある\"\nreversible = false\nblocking = true");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.path().join("specs/x.toml").exists());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout
            .lines()
            .any(|l| l.contains("blocking") && l.contains('1')),
        "blocking な仮定の件数行が無い: {stdout}"
    );
}

#[test]
fn assumption_accepted_without_assume_flag() {
    let body = assumption("id = \"A1\"\nstatement = \"超過入力は切り捨てる\"\nbasis = \"記載が無い\"\nreversible = true");
    let (tmp, out) = run(&body, &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let toml = fs::read_to_string(tmp.path().join("specs/x.toml")).unwrap();
    assert!(toml.contains("[[assumption]]"), "toml: {toml}");
}

#[test]
fn empty_statement_is_violation() {
    let body = assumption("id = \"A1\"\nstatement = \"\"\nbasis = \"根拠\"\nreversible = true");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_violation(&tmp, &out);
}

#[test]
fn empty_basis_is_violation() {
    let body =
        assumption("id = \"A1\"\nstatement = \"切り捨てる\"\nbasis = \"\"\nreversible = true");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_violation(&tmp, &out);
}

#[test]
fn missing_reversible_is_violation() {
    let body = assumption("id = \"A1\"\nstatement = \"切り捨てる\"\nbasis = \"根拠\"");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_violation(&tmp, &out);
}

#[test]
fn irreversible_non_blocking_is_violation() {
    let body = assumption("id = \"A1\"\nstatement = \"切り捨てる\"\nbasis = \"根拠\"\nreversible = false\nblocking = false");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_violation(&tmp, &out);
}

#[test]
fn irreversible_with_blocking_omitted_is_violation() {
    // blocking は省略時 false。不可逆なのに blocking を省略したら違反。
    let body =
        assumption("id = \"A1\"\nstatement = \"切り捨てる\"\nbasis = \"根拠\"\nreversible = false");
    let (tmp, out) = run(&body, &["--assume"]);
    assert_violation(&tmp, &out);
}

#[test]
fn rigor_fail_with_assume_still_exits_13() {
    let (tmp, out) = run(
        "不足。\n\n<<<SPEC_DRAFT>>>\nrigor: fail\nneeds_user: no\nsummary: 穴が大きい",
        &["--assume"],
    );
    assert_violation(&tmp, &out);
}

#[test]
fn prompt_assume_mentions_assumption_block() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    init_repo(repo);
    write_config(repo, "unused");
    fs::write(repo.join("req.md"), "要求\n").unwrap();
    let out = forge(
        repo,
        &["prompt", "--id", "x", "--req", "req.md", "--assume"],
    );
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("assumption"), "stdout: {stdout}");
    assert!(stdout.contains("[[assumption]]"), "stdout: {stdout}");
}

#[test]
fn prompt_without_assume_has_no_assumption_block() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    init_repo(repo);
    write_config(repo, "unused");
    fs::write(repo.join("req.md"), "要求\n").unwrap();
    let out = forge(repo, &["prompt", "--id", "x", "--req", "req.md"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("[[assumption]]"), "stdout: {stdout}");
}
