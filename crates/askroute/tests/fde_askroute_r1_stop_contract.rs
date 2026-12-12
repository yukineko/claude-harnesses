#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde RED tests for requirement R1 (askroute Stop hook), spec
//! /Users/yuki/.local/share/fde-specs/harness-askroute/specs/harness-askroute.toml
//!
//! Covers the R1 acceptance lines that the pre-existing
//! `backlog_20261212_f8_prose_question_not_asked.rs` does not: wiring,
//! fail-closed on undeterminable input, bounded re-entry, turn-boundary
//! (A2) and the question x transcript-readable truth table (A8).
//!
//! Black-box through the `askroute` binary. Until the bin target exists every
//! binary test fails with "askroute binary does not exist"; the wiring tests
//! fail because the plugin files are missing.
//!
//! Controls (expected to hold for any correct implementation, and are RED only
//! because the binary is missing): every test whose name starts with `allow_`.
//!
//! NOT proven here: that `run_guarded` converts a panic into a block (a panic
//! cannot be induced black-box); the exact wording of any block reason; the
//! real Claude Code shape of a Stop-hook feedback user entry (fixture below is
//! an assumption); behaviour of the live plugin after rollout (A9).

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    option_env!("CARGO_BIN_EXE_askroute")
        .expect("askroute binary does not exist yet (R1: askroute stop not implemented)")
}

// ---------------------------------------------------------------- fixtures

const QUESTION: &str = "この内容を `docs/PLAN-harness-under-short-timelines.md` として worktree に書き、`STRATEGY-fde-autonomy.md` の撤退条件を #1 の撤退テストに結び付ける改訂まで進めますか？";
const PLAIN: &str = "## 結果\n計画を整理しました。対応は完了しており、確認が必要な点はありません。";

fn user(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":text}]}})
}
fn user_meta(text: &str) -> Value {
    json!({"type":"user","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":text}]}})
}
fn assistant_text(text: &str) -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":text}]}})
}
fn assistant_ask() -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_1","name":"AskUserQuestion","input":{"questions":[
            {"question":"進めますか？","header":"範囲","multiSelect":false,
             "options":[{"label":"進める (推奨)","description":"進む"},
                        {"label":"止める","description":"現状維持"}]}]}}]}})
}
fn assistant_bash() -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_2","name":"Bash","input":{"command":"ls"}}]}})
}
fn tool_result(id: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":id,"content":"ok"}]}})
}

struct Out {
    code: i32,
    stdout: String,
}

impl Out {
    fn json(&self) -> Option<Value> {
        serde_json::from_str::<Value>(self.stdout.trim()).ok()
    }
    fn is_block(&self) -> bool {
        self.json()
            .and_then(|v| v.get("decision").and_then(Value::as_str).map(|d| d == "block"))
            .unwrap_or(false)
    }
    fn has_system_message(&self) -> bool {
        self.json()
            .and_then(|v| v.get("systemMessage").and_then(Value::as_str).map(|s| !s.is_empty()))
            .unwrap_or(false)
    }
}

/// Run `askroute stop` with HOME / CLAUDE_PROJECT_DIR pinned to the given dirs.
fn run_raw(stdin: &str, home: &Path, project: &Path) -> Out {
    let mut child = Command::new(bin())
        .arg("stop")
        .env("HOME", home)
        .env("CLAUDE_PROJECT_DIR", project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
    }
}

/// How the transcript file is presented to the hook.
enum Tr<'a> {
    /// Well-formed JSONL of these entries.
    Lines(&'a [Value]),
    /// Raw file content (lets a test inject garbage lines).
    Raw(String),
    /// transcript_path points at a file that does not exist.
    Missing,
}

fn jsonl(entries: &[Value]) -> String {
    entries.iter().map(|e| format!("{e}\n")).collect()
}

fn stop(tr: Tr, last_message: Option<&str>) -> Out {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let t: PathBuf = dir.path().join("t.jsonl");
    match &tr {
        Tr::Lines(l) => std::fs::write(&t, jsonl(l)).unwrap(),
        Tr::Raw(s) => std::fs::write(&t, s).unwrap(),
        Tr::Missing => {}
    }
    let mut p = json!({"session_id":"s-r1","hook_event_name":"Stop","stop_hook_active":false,
        "transcript_path":t.to_string_lossy()});
    if let Some(m) = last_message {
        p["last_assistant_message"] = json!(m);
    }
    run_raw(&p.to_string(), home.path(), dir.path())
}

fn assert_block(o: &Out, why: &str) {
    assert_eq!(o.code, 0, "{why}; stdout: {}", o.stdout);
    assert!(o.is_block(), "{why}: must block; stdout: {}", o.stdout);
}
fn assert_allow(o: &Out, why: &str) {
    assert_eq!(o.code, 0, "{why}; stdout: {}", o.stdout);
    assert!(!o.is_block(), "{why}: must allow; stdout: {}", o.stdout);
}

// ------------------------------------------------------------------ wiring

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn repo_root() -> PathBuf {
    crate_dir().parent().unwrap().parent().unwrap().to_path_buf()
}
fn read_json(p: &Path) -> Value {
    let s = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{} unreadable: {e}", p.display()));
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("{} not JSON: {e}", p.display()))
}

#[test]
fn wiring_hooks_json_declares_stop_hook_with_stop_subcommand() {
    let v = read_json(&crate_dir().join("hooks/hooks.json"));
    let stops = v["hooks"]["Stop"].as_array().expect("hooks.Stop must be an array");
    let found = stops.iter().any(|g| {
        g["hooks"].as_array().is_some_and(|hs| {
            hs.iter().any(|h| {
                h["command"].as_str() == Some("${CLAUDE_PLUGIN_ROOT}/bin/askroute stop")
            })
        })
    });
    assert!(found, "Stop hook with command `${{CLAUDE_PLUGIN_ROOT}}/bin/askroute stop` missing: {v}");
}

#[test]
fn wiring_plugin_json_launcher_and_marketplace_exist_with_equal_versions() {
    let plugin = read_json(&crate_dir().join(".claude-plugin/plugin.json"));
    assert_eq!(plugin["name"], "askroute", "plugin.json name");
    let pv = plugin["version"].as_str().expect("plugin.json version").to_string();

    let launcher = crate_dir().join("bin/askroute");
    assert!(launcher.is_file(), "launcher {} must exist", launcher.display());

    let cargo = std::fs::read_to_string(crate_dir().join("Cargo.toml")).unwrap();
    let cv = cargo
        .lines()
        .skip_while(|l| l.trim() != "[package]")
        .skip(1)
        .take_while(|l| !l.trim_start().starts_with('['))
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("version")
                .and_then(|r| r.trim_start().strip_prefix('='))
                .map(|r| r.trim().trim_matches('"').to_string())
        })
        .expect("Cargo.toml [package].version");

    let m = read_json(&repo_root().join(".claude-plugin/marketplace.json"));
    let entry = m["plugins"]
        .as_array()
        .expect("marketplace plugins")
        .iter()
        .find(|e| e["name"] == "askroute")
        .expect("marketplace.json must have an `askroute` entry");
    let mv = entry["version"].as_str().expect("marketplace entry version");
    assert_eq!(cv, pv, "Cargo.toml vs plugin.json version");
    assert_eq!(mv, pv, "marketplace entry vs plugin.json version");
}

#[test]
fn wiring_launcher_is_mode_100755_in_git_index() {
    let o = Command::new("git")
        .args(["ls-files", "-s", "--", "crates/askroute/bin/askroute"])
        .current_dir(repo_root())
        .output()
        .expect("git must run (undetermined is not a pass)");
    assert!(o.status.success(), "git ls-files failed");
    let s = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        s.starts_with("100755 "),
        "launcher must be tracked with mode 100755 in the git index; got: {s:?}"
    );
}

// ------------------------------------------------------ fail-closed (accept 3)

#[test]
fn block_on_non_json_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let o = run_raw("this is not json", home.path(), dir.path());
    assert_block(&o, "non-JSON stdin is undeterminable");
}

#[test]
fn block_when_transcript_missing_and_no_last_message() {
    let o = stop(Tr::Missing, None);
    assert_block(&o, "no last_assistant_message and transcript unreadable");
}

#[test]
fn block_when_transcript_missing_and_last_message_has_question() {
    let o = stop(Tr::Missing, Some(QUESTION));
    assert_block(&o, "question present, transcript unreadable (A8)");
}

#[test]
fn block_when_transcript_has_bad_middle_line_and_no_last_message() {
    let raw = format!("{}\nnot json at all\n{}", user("やって"), assistant_text(PLAIN));
    let o = stop(Tr::Raw(raw), None);
    assert_block(&o, "malformed non-final JSONL line, no last_assistant_message");
}

#[test]
fn block_when_transcript_has_bad_middle_line_and_last_message_has_question() {
    let raw = format!("{}\nnot json at all\n{}\n", user("やって"), assistant_text(QUESTION));
    let o = stop(Tr::Raw(raw), Some(QUESTION));
    assert_block(&o, "malformed non-final JSONL line, question present (A8)");
}

#[test]
fn allow_when_only_the_final_line_is_malformed_and_ask_was_called() {
    // "最終行以外に不正な JSONL 行" only: a torn final line is tolerated.
    let raw = format!(
        "{}{}{}{{\"type\":\"assistant\",\"mess",
        jsonl(&[user("計画を書いて")]),
        jsonl(&[assistant_ask()]),
        jsonl(&[tool_result("toolu_1")]),
    );
    let o = stop(Tr::Raw(raw), Some(QUESTION));
    assert_allow(&o, "malformed FINAL line must not be treated as a bad transcript");
}

#[test]
fn reentry_after_own_block_allows_with_system_message() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let t = dir.path().join("t.jsonl");
    std::fs::write(&t, jsonl(&[user("計画を書いて"), assistant_text(QUESTION)])).unwrap();
    let mk = |active: bool| {
        json!({"session_id":"s-r1-reentry","hook_event_name":"Stop","stop_hook_active":active,
            "transcript_path":t.to_string_lossy(),"last_assistant_message":QUESTION})
        .to_string()
    };
    let first = run_raw(&mk(false), home.path(), dir.path());
    assert_block(&first, "first stop with a prose question");
    let second = run_raw(&mk(true), home.path(), dir.path());
    assert_eq!(second.code, 0, "stdout: {}", second.stdout);
    assert!(!second.is_block(), "re-entry right after own block must allow; stdout: {}", second.stdout);
    assert!(
        second.has_system_message(),
        "bounded re-entry allow must carry a systemMessage; stdout: {}",
        second.stdout
    );
}

// ---------------------------------------------------- turn boundary (accept 4)

#[test]
fn allow_ask_before_ismeta_user_entry_still_counts_as_same_turn() {
    let o = stop(
        Tr::Lines(&[
            user("計画を書いて"),
            assistant_ask(),
            tool_result("toolu_1"),
            user_meta("<system-reminder>context</system-reminder>"),
            assistant_text(QUESTION),
        ]),
        Some(QUESTION),
    );
    assert_allow(&o, "isMeta user entry must not move the turn boundary (A2)");
}

#[test]
fn allow_ask_before_stop_hook_feedback_entry_still_counts_as_same_turn() {
    // Fixture assumption: Claude Code injects Stop-hook feedback as a plain
    // user text entry beginning "Stop hook feedback:".
    let o = stop(
        Tr::Lines(&[
            user("計画を書いて"),
            assistant_ask(),
            tool_result("toolu_1"),
            user("Stop hook feedback:\n[askroute]: previous block reason"),
            assistant_text(QUESTION),
        ]),
        Some(QUESTION),
    );
    assert_allow(&o, "Stop-hook feedback user entry must not move the turn boundary (A2)");
}

#[test]
fn block_ask_in_previous_turn_does_not_count() {
    let o = stop(
        Tr::Lines(&[
            user("計画を書いて"),
            assistant_ask(),
            tool_result("toolu_1"),
            user("次に進んで"),
            assistant_text(QUESTION),
        ]),
        Some(QUESTION),
    );
    assert_block(&o, "AskUserQuestion before the last real user text belongs to an earlier turn");
}

#[test]
fn block_when_turn_boundary_undeterminable_and_question_present() {
    // No user text entry at all: the boundary cannot be decided.
    let o = stop(Tr::Lines(&[assistant_ask(), tool_result("toolu_1"), assistant_text(QUESTION)]), Some(QUESTION));
    assert_block(&o, "no user text entry -> boundary undeterminable, question present");
}

#[test]
fn block_when_stale_transcript_and_no_last_message() {
    // Last assistant text precedes the last tool_result: final answer not flushed.
    let o = stop(
        Tr::Lines(&[user("やって"), assistant_text(PLAIN), assistant_bash(), tool_result("toolu_2")]),
        None,
    );
    assert_block(&o, "stale transcript and no last_assistant_message (undetermined)");
}

#[test]
fn allow_no_final_assistant_line_but_ask_in_turn_and_question_in_payload() {
    let o = stop(
        Tr::Lines(&[user("計画を書いて"), assistant_ask(), tool_result("toolu_1")]),
        Some(QUESTION),
    );
    assert_allow(&o, "transcript lacks the final assistant line, but the turn has AskUserQuestion");
}

#[test]
fn allow_stale_transcript_but_payload_answer_has_no_question() {
    let o = stop(
        Tr::Lines(&[user("やって"), assistant_text(QUESTION), assistant_bash(), tool_result("toolu_2")]),
        Some(PLAIN),
    );
    assert_allow(&o, "payload answer has no question; stale transcript must not block (A8)");
}

// ------------------------------------------- A8 truth table (question x readable)

#[test]
fn allow_no_question_and_transcript_unreadable() {
    let o = stop(Tr::Missing, Some(PLAIN));
    assert_allow(&o, "no question + transcript unreadable (A8: judge final answer first)");
}

#[test]
fn allow_no_question_and_transcript_malformed() {
    let raw = format!("{}\nnot json at all\n{}\n", user("やって"), assistant_text(PLAIN));
    let o = stop(Tr::Raw(raw), Some(PLAIN));
    assert_allow(&o, "no question + malformed transcript (A8)");
}

#[test]
fn allow_no_question_and_transcript_readable() {
    let o = stop(Tr::Lines(&[user("やって"), assistant_text(PLAIN)]), Some(PLAIN));
    assert_allow(&o, "no question + readable transcript");
}

#[test]
fn block_question_and_transcript_readable_without_ask() {
    let o = stop(Tr::Lines(&[user("やって"), assistant_text(QUESTION)]), Some(QUESTION));
    assert_block(&o, "question + readable transcript, no AskUserQuestion");
}
