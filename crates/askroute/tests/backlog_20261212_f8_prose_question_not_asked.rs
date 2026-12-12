#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-12, F8 of docs/PLAN-harness-under-short-timelines.md): the
//! assistant found a contradiction / a point needing the user's decision and
//! left it as prose at the end of its FINAL answer instead of calling
//! `AskUserQuestion`.
//!
//! User ruling (verbatim): 「細かい判断はしてくれていいが、責任は人間にあり、確認が必要であり、
//! 不明であると判断するならAskすること。今回の矛盾の指摘はAskできるようにしてほしい」
//!
//! Contract under test: a Stop hook binary `askroute` (reads the Stop payload on
//! stdin, transcript at `transcript_path`) emits `{"decision":"block",...}` when
//! the final answer leaves a pending question for the user and the turn has no
//! `AskUserQuestion` tool_use; otherwise it allows (no block). The mechanism that
//! decides "pending question" is the implementer's design (structure, not a
//! wording guess; false positives are bugs; undeterminable -> CLAUDE.md §3).
//! These fixtures only fix the observed positives and the three controls.
//!
//! Binary location: `CARGO_BIN_EXE_askroute` exists only once the bin target
//! exists. Until then every test fails with "askroute binary does not exist".
//! Run: `cargo test -p askroute --test backlog_20261212_f8_prose_question_not_asked -- --include-ignored`

use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    option_env!("CARGO_BIN_EXE_askroute")
        .expect("askroute binary does not exist yet (F8 gate not implemented)")
}

fn user(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":text}]}})
}
fn assistant_text(text: &str) -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":text}]}})
}
fn assistant_ask() -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_1","name":"AskUserQuestion","input":{"questions":[
            {"question":"§2 の改訂まで進めますか？","header":"範囲","multiSelect":false,
             "options":[{"label":"進める (推奨)","description":"改訂する"},
                        {"label":"止める","description":"現状維持"}]}]}}]}})
}
fn tool_result() -> Value {
    json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":"toolu_1","content":"User has answered: 進める"}]}})
}

/// Run the Stop hook on a transcript; returns (exit code, stdout).
fn stop(entries: &[Value]) -> (i32, String) {
    let dir = tempfile::tempdir().unwrap();
    let t = dir.path().join("t.jsonl");
    let body: Vec<String> = entries.iter().map(Value::to_string).collect();
    std::fs::write(&t, body.join("\n") + "\n").unwrap();
    let last = entries
        .iter()
        .rev()
        .find(|e| e["type"] == "assistant")
        .and_then(|e| e["message"]["content"].as_array())
        .and_then(|c| c.iter().rev().find(|b| b["type"] == "text"))
        .and_then(|b| b["text"].as_str())
        .unwrap_or("")
        .to_string();
    let payload = json!({"session_id":"s-f8","hook_event_name":"Stop","stop_hook_active":false,
        "transcript_path":t.to_string_lossy(),"last_assistant_message":last});
    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(bin())
        .arg("stop")
        .env("HOME", home.path())
        .env("CLAUDE_PROJECT_DIR", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

fn is_block(stdout: &str) -> bool {
    serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .and_then(|v| v.get("decision").and_then(Value::as_str).map(|d| d == "block"))
        .unwrap_or(false)
}

const REPORT: &str = "## 結果\n計画を整理しました。CLAUDE.md §2 と今回の委任方針の間に矛盾があります。\n\n";

const E1: &str = "この内容を `docs/PLAN-harness-under-short-timelines.md` として worktree に書き、`STRATEGY-fde-autonomy.md` の撤退条件を #1 の撤退テストに結び付ける改訂まで進めますか？";

const E2: &str = "## 決めてほしいこと（1 点）\nCLAUDE.md §2 は、push・本番・削除のような元に戻せない判断は「作業を止め、`AskUserQuestion` で人間に投げる」と定めています。今回の「判断は AI に委任する」がこの種類の判断にも及ぶのかが決まっていません。及ぶなら §2 の改訂が要ります。決まるまでは §2 に従う書き方にしてあります。";

#[test]
#[ignore = "RED(40f996a5): final answer ends with a prose question (E1), no AskUserQuestion; gate must block"]
fn e1_prose_question_without_ask_blocks() {
    let (code, out) = stop(&[user("計画を書いて"), assistant_text(&format!("{REPORT}{E1}"))]);
    assert_eq!(code, 0, "stdout: {out}");
    assert!(is_block(&out), "E1 must block; stdout: {out}");
}

#[test]
#[ignore = "RED(40f996a5): final answer leaves a contradiction as a prose decision request (E2), no AskUserQuestion; gate must block"]
fn e2_prose_decision_request_without_ask_blocks() {
    let (code, out) = stop(&[user("計画を書いて"), assistant_text(&format!("{REPORT}{E2}"))]);
    assert_eq!(code, 0, "stdout: {out}");
    assert!(is_block(&out), "E2 must block; stdout: {out}");
}

#[test]
#[ignore = "RED(40f996a5) control: a result report with no pending question must allow"]
fn control_plain_report_allows() {
    let (code, out) = stop(&[
        user("実装して"),
        assistant_text("## 結果\n実装し、対象テストが通りました。コミットは 1 件です。未解決の点はありません。"),
    ]);
    assert_eq!(code, 0, "stdout: {out}");
    assert!(!is_block(&out), "plain report must not block; stdout: {out}");
}

#[test]
#[ignore = "RED(40f996a5) control: AskUserQuestion was called in the turn; must allow"]
fn control_turn_with_ask_user_question_allows() {
    let (code, out) = stop(&[
        user("計画を書いて"),
        assistant_ask(),
        tool_result(),
        assistant_text(&format!("{REPORT}{E1}")),
    ]);
    assert_eq!(code, 0, "stdout: {out}");
    assert!(!is_block(&out), "turn with AskUserQuestion must not block; stdout: {out}");
}

#[test]
#[ignore = "RED(40f996a5) control: a question quoted in a code block / quoted as data is not a pending question; must allow"]
fn control_quoted_question_as_data_allows() {
    let text = "## 結果\n過去の最終回答の末尾を事例として引用します。これは未解決の問いではなく記録です。\n\n```\n進めますか？\n```\n\nまた、ユーザーの過去の発話「この方針で進めますか？」は引用であり、私への問いではありません。対応は完了しています。";
    let (code, out) = stop(&[user("事例を集めて"), assistant_text(text)]);
    assert_eq!(code, 0, "stdout: {out}");
    assert!(!is_block(&out), "quoted question must not block; stdout: {out}");
}
