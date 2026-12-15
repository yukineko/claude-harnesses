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
    env!("CARGO_BIN_EXE_askroute")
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

/// Terminal marker (A5): required when the project has an open backlog item.
fn done(m: &str) -> String {
    format!("{m}\n\n[stop:done]")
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
    let o = stop(Tr::Raw(raw), Some(&done(QUESTION)));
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
        Some(&done(QUESTION)),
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
        Some(&done(QUESTION)),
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
        Some(&done(QUESTION)),
    );
    assert_allow(&o, "transcript lacks the final assistant line, but the turn has AskUserQuestion");
}

#[test]
fn allow_stale_transcript_but_payload_answer_has_no_question() {
    let o = stop(
        Tr::Lines(&[user("やって"), assistant_text(QUESTION), assistant_bash(), tool_result("toolu_2")]),
        Some(&done(PLAIN)),
    );
    assert_allow(&o, "payload answer has no question; stale transcript must not block (A8)");
}

// ------------------------------------------- A8 truth table (question x readable)

#[test]
fn allow_no_question_and_transcript_unreadable() {
    let o = stop(Tr::Missing, Some(&done(PLAIN)));
    assert_allow(&o, "no question + transcript unreadable (A8: judge final answer first)");
}

#[test]
fn allow_no_question_and_transcript_malformed() {
    let raw = format!("{}\nnot json at all\n{}\n", user("やって"), assistant_text(PLAIN));
    let o = stop(Tr::Raw(raw), Some(&done(PLAIN)));
    assert_allow(&o, "no question + malformed transcript (A8)");
}

#[test]
fn allow_no_question_and_transcript_readable() {
    let o = stop(Tr::Lines(&[user("やって"), assistant_text(PLAIN)]), Some(&done(PLAIN)));
    assert_allow(&o, "no question + readable transcript");
}

#[test]
fn block_question_and_transcript_readable_without_ask() {
    let o = stop(Tr::Lines(&[user("やって"), assistant_text(QUESTION)]), Some(QUESTION));
    assert_block(&o, "question + readable transcript, no AskUserQuestion");
}

// =============================================================== rework tests
// Appended after adversarial verification FAILed commit 0be7e6b54.

fn readable(text: &str) -> Out {
    stop(Tr::Lines(&[user("やって"), assistant_text(text)]), Some(text))
}

// ---- 1. re-entry negatives (bounded contract, accept 3) ----

/// Run one Stop with explicit session / active / HOME; transcript is a readable
/// turn whose final answer is QUESTION with no AskUserQuestion.
fn reentry(session: Option<&str>, active: bool, home: &Path, project: &Path) -> Out {
    let t = project.join("t.jsonl");
    std::fs::write(&t, jsonl(&[user("やって"), assistant_text(QUESTION)])).unwrap();
    let mut p = json!({"hook_event_name":"Stop","stop_hook_active":active,
        "transcript_path":t.to_string_lossy(),"last_assistant_message":QUESTION});
    if let Some(s) = session {
        p["session_id"] = json!(s);
    }
    let mut child = Command::new(bin())
        .arg("stop")
        .env("HOME", home)
        .env("CLAUDE_PROJECT_DIR", project)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(p.to_string().as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
    }
}

#[test]
fn reentry_without_own_marker_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let o = reentry(Some("s-r1-nomarker"), true, home.path(), dir.path());
    assert_block(&o, "stop_hook_active:true but no marker of our own block (another gate blocked)");
}

#[test]
fn reentry_with_unreadable_marker_state_allows_with_system_message() {
    let dir = tempfile::tempdir().unwrap();
    let junk = tempfile::tempdir().unwrap();
    // HOME is a regular file: no state dir can be created or read beneath it.
    let home_file = junk.path().join("home-is-a-file");
    std::fs::write(&home_file, "x").unwrap();
    let o = reentry(Some("s-r1-unreadable"), true, &home_file, dir.path());
    assert_eq!(o.code, 0, "stdout: {}", o.stdout);
    assert!(!o.is_block(), "unreadable marker on re-entry must allow explicitly; stdout: {}", o.stdout);
    assert!(o.has_system_message(), "explicit allow needs a systemMessage; stdout: {}", o.stdout);
}

#[test]
fn reentry_without_session_id_allows_with_system_message() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let o = reentry(None, true, home.path(), dir.path());
    assert_eq!(o.code, 0, "stdout: {}", o.stdout);
    assert!(!o.is_block(), "no session id on re-entry must allow explicitly; stdout: {}", o.stdout);
    assert!(o.has_system_message(), "explicit allow needs a systemMessage; stdout: {}", o.stdout);
}

#[test]
fn first_stop_always_judges_even_with_stale_marker() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let first = reentry(Some("s-r1-stale"), false, home.path(), dir.path());
    assert_block(&first, "first stop, question");
    // A marker from the previous block is now on disk; a NEW chain's first
    // stop (active:false) must judge again, not be allowed by the marker.
    let again = reentry(Some("s-r1-stale"), false, home.path(), dir.path());
    assert_block(&again, "active:false with a stale marker present must still block");
}

// ---- 3. independent controls (quoted / answered questions allow) ----

#[test]
fn allow_question_inside_fenced_code_block() {
    let o = readable(&done("## 結果\n過去の文面を記録します。\n\n```text\nこの方針で進めますか？\n```\n\n対応は完了しました。"));
    assert_allow(&o, "question inside a fenced code block");
}

#[test]
fn allow_question_inside_blockquote() {
    let o = readable(&done("## 結果\n引用します。\n\n> この方針で進めますか？\n\n以上で対応は完了です。"));
    assert_allow(&o, "question inside a > blockquote");
}

#[test]
fn allow_question_inside_corner_brackets() {
    let o = readable(&done("## 結果\nユーザーは「この方針で進めますか？」と書いていました。その件は対応済みです。"));
    assert_allow(&o, "question inside 「」");
}

#[test]
fn allow_question_already_asked_via_ask_user_question_in_turn() {
    let o = stop(
        Tr::Lines(&[user("計画を書いて"), assistant_ask(), tool_result("toolu_1"), assistant_text(QUESTION)]),
        Some(&done(QUESTION)),
    );
    assert_allow(&o, "turn already called AskUserQuestion");
}

#[test]
fn allow_answered_rhetorical_question_inline() {
    let o = readable(&done("## 結果\nなぜ落ちたか？ 原因は X でした。修正済みです。"));
    assert_allow(&o, "rhetorical question answered in the same line");
}

// ---- 4. option bullets (main-session ruling, CLAUDE.md §3 restrictive side) ----

#[test]
fn block_question_followed_by_option_bullets() {
    // A question followed by a bullet list is the canonical pending question
    // with options. (The rhetorical-question-answered-by-bullets case is an
    // accepted known false positive, filed separately.)
    let o = readable("どちらで進めますか？\n- A: 先に X\n- B: 先に Y");
    assert_block(&o, "question followed by option bullets, no AskUserQuestion");
}

// ---- 4. verifier-found false positives (must allow) ----

#[test]
fn allow_decision_heading_with_none_in_parenthetical_body() {
    let o = readable(&done("## 決めてほしいこと\n該当なし（すべて自分で決めました）"));
    assert_allow(&o, "FP (ii): decision heading, body says nothing to decide");
}

#[test]
fn allow_decision_heading_with_none_in_heading() {
    let o = readable(&done("## 決めてほしいこと（なし）\n全項目を自分で判断しました。"));
    assert_allow(&o, "FP (iii): decision heading marked なし, body says all decided");
}

// ---- 2. vocabulary lives in data, not in src string literals ----

/// Minimal parser for the flat `key = "str"` / `key = [ "a", "b" ]` TOML subset.
fn parse_vocab(s: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut cur: Option<(String, Vec<String>, bool)> = None; // (key, vals, in_array)
    for raw in s.lines() {
        let line = raw.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let (mut rest, is_new) = match &cur {
            Some((_, _, true)) => (line.to_string(), false),
            _ => {
                let (k, v) = line.split_once('=').unwrap_or_else(|| panic!("vocab.toml: bad line {line:?}"));
                cur = Some((k.trim().to_string(), Vec::new(), false));
                (v.trim().to_string(), true)
            }
        };
        let c = cur.as_mut().unwrap();
        if is_new && rest.starts_with('[') {
            c.2 = true;
            rest = rest[1..].to_string();
        }
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => {
                    let mut v = String::new();
                    while let Some(x) = chars.next() {
                        match x {
                            '\\' => match chars.next() {
                                Some('t') => v.push('\t'),
                                Some('n') => v.push('\n'),
                                Some(o) => v.push(o),
                                None => break,
                            },
                            '"' => break,
                            o => v.push(o),
                        }
                    }
                    c.1.push(v);
                }
                ']' => c.2 = false,
                '#' => break,
                _ => {}
            }
        }
        if !c.2 {
            out.push((c.0.clone(), c.1.clone()));
            cur = None;
        }
    }
    assert!(cur.is_none(), "vocab.toml: unterminated array");
    out
}

/// Every string literal in Rust source (comments skipped; raw strings handled).
fn string_literals(src: &str) -> Vec<String> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            let mut depth = 1;
            i += 2;
            while i < b.len() && depth > 0 {
                if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if b[i] == '*' && b.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if c == 'r'
            && matches!(b.get(i + 1), Some('"') | Some('#'))
            && (i == 0 || !(b[i - 1].is_alphanumeric() || b[i - 1] == '_'))
        {
            let mut j = i + 1;
            let mut hashes = 0;
            while b.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) != Some(&'"') {
                i += 1;
                continue;
            }
            j += 1;
            let start = j;
            while j < b.len() {
                if b[j] == '"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&'#')) {
                    break;
                }
                j += 1;
            }
            out.push(b[start..j.min(b.len())].iter().collect());
            i = j + 1 + hashes;
        } else if c == '"' {
            let mut v = String::new();
            i += 1;
            while i < b.len() && b[i] != '"' {
                if b[i] == '\\' {
                    i += 1;
                }
                if i < b.len() {
                    v.push(b[i]);
                }
                i += 1;
            }
            out.push(v);
            i += 1;
        } else if c == '\'' {
            // char literal ('x' or '\x') vs lifetime
            if b.get(i + 1) == Some(&'\\') {
                i += 2;
                while i < b.len() && b[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if b.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

#[test]
fn vocab_toml_parses_and_every_list_is_non_empty() {
    let s = std::fs::read_to_string(crate_dir().join("data/vocab.toml")).expect("data/vocab.toml");
    let v = parse_vocab(&s);
    assert!(!v.is_empty(), "vocab.toml has no keys");
    for (k, vals) in &v {
        assert!(!vals.is_empty(), "vocab.toml key {k:?} is empty");
        assert!(vals.iter().all(|x| !x.is_empty()), "vocab.toml key {k:?} has an empty entry");
    }
}

#[test]
fn no_src_string_literal_contains_a_vocabulary_entry() {
    let s = std::fs::read_to_string(crate_dir().join("data/vocab.toml")).expect("data/vocab.toml");
    let entries: Vec<String> = parse_vocab(&s)
        .into_iter()
        .flat_map(|(_, v)| v)
        // symbol-only entries (？ ? and trailing-ignored characters) are structural (V8)
        .filter(|e| e.chars().any(|c| c.is_alphanumeric()))
        .collect();
    assert!(!entries.is_empty(), "no non-symbol vocabulary entries to check");
    let mut hits = Vec::new();
    for f in std::fs::read_dir(crate_dir().join("src")).expect("src dir") {
        let p = f.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap();
        for lit in string_literals(&text) {
            for e in &entries {
                if lit.contains(e.as_str()) {
                    let short: String = lit.chars().take(40).collect();
                    hits.push(format!("{}: entry {e:?} in literal {short:?}", p.file_name().unwrap().to_string_lossy()));
                }
            }
        }
    }
    assert!(hits.is_empty(), "vocabulary wording must live in data/vocab.toml only; found in src:\n{}", hits.join("\n"));
}

// ---- none-marker matching: no suffix/substring false negatives ----

#[test]
fn block_decision_section_whose_body_merely_ends_with_a_none_marker_word() {
    // (a) body ends with "てください。" but contains a none-like substring elsewhere
    let o = readable("## 決めてほしいこと\nA 案を標準と見なし、B 案は廃止してよいか決めてください。");
    assert_block(&o, "(a) real decision request, no AskUserQuestion");
}

#[test]
fn block_decision_section_with_none_like_phrase_before_the_real_request() {
    // (b) "ありません" appears inside the first sentence, the request follows
    let o = readable("## 決めてほしいこと\n急ぎではありません。A と B のどちらで進めるか決めてください。");
    assert_block(&o, "(b) none-marker word mid-body must not clear the section");
}

#[test]
fn block_decision_heading_with_none_like_parenthetical_but_real_body() {
    // (c) heading text "(前例なし)" contains なし but the body asks for a decision
    let o = readable("## 決めてほしいこと: 移行方式 (前例なし)\nA と B のどちらで進めるか決めてください。");
    assert_block(&o, "(c) なし inside heading detail must not clear a real request");
}

#[test]
fn allow_decision_section_body_exactly_nashi() {
    let o = readable(&done("## 決めてほしいこと\nなし"));
    assert_allow(&o, "body is exactly なし");
}

#[test]
fn allow_decision_section_body_tokuni_nashi_with_note() {
    let o = readable(&done("## 決めてほしいこと\n特になし（A は採用済み）"));
    assert_allow(&o, "body starts with 特になし and a parenthetical note");
}
