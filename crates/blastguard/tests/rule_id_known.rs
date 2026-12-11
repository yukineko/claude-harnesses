#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! blastguard が deny を出すとき、usage ログの rule は空でも "unknown" でもない。
//!
//! 各ケースは (1) stdout が実際に deny であること (2) その usage 行の rule が known、
//! の順に確認する。(1) を満たさない入力は rule 検査の対象外ではなく、失敗として出る
//! (deny でない入力を黙って通さない)。
//!
//! 証明しないこと: rule 名が「適切」か (known かどうかだけ)、列挙した 4 入力以外の deny、
//! Ask 判定の rule、rule 名の安定性。

#[path = "support/bounded.rs"]
mod bounded;

use std::path::Path;
use std::process::{Command, Stdio};

/// (stdout, usage 行のうち blastguard の deny 行) を返す。
fn run(base: &Path, command: &str) -> (String, Vec<serde_json::Value>) {
    let usage = base.join("usage");
    let home = base.join("home");
    let cwd = base.join("proj");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(base.join("tmpdir")).unwrap();
    let p = serde_json::json!({
        "session_id": "rule-id-known",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store"))
        .env("HARNESS_USAGE_DIR", &usage)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut lines = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&usage) {
        for e in rd {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                for l in std::fs::read_to_string(&path).unwrap().lines() {
                    lines.push(serde_json::from_str::<serde_json::Value>(l).unwrap());
                }
            }
        }
    }
    let lines = lines
        .into_iter()
        .filter(|v| v["name"] == "blastguard" && v["outcome"] == "deny")
        .collect();
    (stdout, lines)
}

fn assert_deny_has_known_rule(command: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let (stdout, deny) = run(tmp.path(), command);
    assert!(
        stdout.contains("\"deny\""),
        "{command:?}: stdout が deny でない (入力を見直すこと): {stdout}"
    );
    assert_eq!(
        deny.len(),
        1,
        "{command:?}: deny の usage 行は 1 本: {deny:?}"
    );
    let rule = deny[0]["rule"].as_str().unwrap_or("");
    assert!(
        !rule.is_empty() && rule != "unknown",
        "{command:?}: rule が known でない: {:?} (stdout: {stdout})",
        deny[0]
    );
}

#[test]
fn force_push_main_deny_has_known_rule() {
    assert_deny_has_known_rule("git push --force origin main");
}

#[test]
fn sudo_rm_deny_has_known_rule() {
    assert_deny_has_known_rule("sudo rm x");
}

#[test]
fn tee_etc_hosts_deny_has_known_rule() {
    assert_deny_has_known_rule("tee /etc/hosts");
}

#[test]
fn rm_rf_root_control_has_known_rule() {
    assert_deny_has_known_rule("rm -rf /");
}
