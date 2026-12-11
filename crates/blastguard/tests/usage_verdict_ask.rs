#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 (harness-wave1) follow-up: the Ask path of blastguard's usage telemetry.
//!
//! "Ask" の実態（観測）: 2026-12-04 の Ask 根絶裁定以降、hook の stdout に
//! `permissionDecision":"ask"` が出る経路は無く、former Ask は
//! 「former Ask, denied for autonomous operation」印付きの deny として出力される
//! （tests/subagent_no_ask.rs の `main_thread_former_ask_is_denied_not_asked`）。
//! よって「Ask を返す入力」は「former Ask 印付き deny になる入力」で特定する。
//! 本ファイルはその入力で usage log に何が記録されるかを突く。
//! Deny 対照（rm -rf /）と Allow 対照を同じ harness で走らせ、
//! 「行が増えない／増える」が harness の欠陥ではないことを示す。

#[path = "support/bounded.rs"]
mod bounded;

use std::path::Path;
use std::process::{Command, Stdio};

/// subagent_no_ask.rs の ASK_CMD（former Ask になる入力）。
struct Ran {
    stdout: String,
    /// blastguard の非 invoked 行。
    lines: Vec<serde_json::Value>,
}

fn run(base: &Path, command: &str) -> Ran {
    let p = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    run_raw(base, &p.to_string(), base)
}

/// `payload` をそのまま stdin に流す。`cwd` は git work tree 内（former Ask の
/// 入力が git 判定に依存するため。subagent_no_ask.rs も cargo test の cwd で走る）。
fn run_raw(base: &Path, payload: &str, cwd: &Path) -> Ran {
    let home = base.join("home");
    let usage = base.join("usage");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(base.join("tmpdir")).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", base.join("tmpdir"))
        .env("CLAUDE_CODE_SESSION_ID", "usage-verdict-ask")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store"))
        .env("HARNESS_USAGE_DIR", &usage)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert!(out.status.success(), "hook exited {:?}", out.status);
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
        .filter(|v| v["name"] == "blastguard" && v["outcome"] != "invoked")
        .collect();
    Ran {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        lines,
    }
}

const FORMER_ASK_MARK: &str = "former Ask, denied for autonomous operation";

/// 同一 harness の Deny 対照: 純 Deny は deny として 1 行記録される
/// （＝この harness は記録を観測できる）。
#[test]
fn control_plain_deny_records_one_deny_line_on_same_harness() {
    let tmp = tempfile::tempdir().unwrap();
    let r = run(tmp.path(), "rm -rf /");
    assert!(
        !r.stdout.contains(FORMER_ASK_MARK),
        "rm -rf / is a plain deny"
    );
    assert_eq!(r.lines.len(), 1, "{:?}", r.lines);
    assert_eq!(r.lines[0]["outcome"], "deny");
}

/// 読めない payload（hermetic な former Ask）。cwd 非依存。
const UNREADABLE: &str = r#"{"tool_name":"Bash","tool_in"#;

/// 対照 + 記録: 読めない payload は former Ask 印付きで返り、usage に 1 行
/// （非空 rule）が残る。outcome の語は問わない。
#[test]
fn unreadable_payload_former_ask_records_one_line_with_a_rule() {
    let tmp = tempfile::tempdir().unwrap();
    let r = run_raw(tmp.path(), UNREADABLE, tmp.path());
    assert!(r.stdout.contains(FORMER_ASK_MARK), "control: {}", r.stdout);
    assert_eq!(r.lines.len(), 1, "exactly one line: {:?}", r.lines);
    let rule = r.lines[0]["rule"].as_str().unwrap_or("");
    assert!(!rule.is_empty(), "non-empty rule: {:?}", r.lines[0]);
}

/// 判断 2026-12-11（測れない仕様の判断。可逆）: Ask 根絶裁定（2026-12-04）以降、former Ask は
/// deny として出力される。usage ログは「実際に出した判定」を記録する（記録と挙動を食い違わせない）
/// ので outcome は "deny"。当初 spec (c) の outcome=ask はこの裁定と矛盾していたため置き換えた。
#[test]
fn unreadable_payload_former_ask_is_recorded_as_the_emitted_deny() {
    let tmp = tempfile::tempdir().unwrap();
    let r = run_raw(tmp.path(), UNREADABLE, tmp.path());
    assert!(r.stdout.contains(FORMER_ASK_MARK), "control: {}", r.stdout);
    assert_eq!(r.lines.len(), 1, "exactly one line: {:?}", r.lines);
    assert_eq!(r.lines[0]["outcome"], "deny", "{:?}", r.lines[0]);
}
