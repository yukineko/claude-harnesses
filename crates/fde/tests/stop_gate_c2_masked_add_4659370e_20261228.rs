// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/gate-block-to-issue.md C2 / C3: `fde stop-gate` blocks a turn that
//! ends after a gate deny with neither a successful `backlog add` nor a
//! successful `fde pending add` after it.
//! Run: `cargo test -p fde --test stop_gate_deny_followup_20261222`.
//!
//! Transcript line shapes follow real Claude Code JSONL: a PreToolUse deny is a
//! `tool_result` with `is_error: true` whose string content is
//! `PreToolUse:<Tool> hook error: <reason>`, on a `type: "user"` line that also
//! carries `toolUseResult` / `toolDenialKind`.
//!
//! Written by a test author independent of the implementer (CLAUDE.md 2(a)).

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, git, show, stdout, Engagement, TempPlace, TEST_SESSION_ID};
use serde_json::{json, Value};

/// The sentence every gate appends to a deny reason (C1).
const HINT: &str = "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。";
const MARK: &str = "zz-deny-marker-7f31";
const UNDETERMINED: &str = "判定できなかった";

// ---- transcript fixture

fn prompt(text: &str) -> Value {
    json!({"type": "user", "isSidechain": false, "promptSource": "typed",
           "origin": {"kind": "human"},
           "message": {"role": "user", "content": text}})
}

/// A line Claude Code injects (Stop hook block reason, system reminder, ...).
fn injected_meta(text: &str) -> Value {
    json!({"type": "user", "isSidechain": false, "isMeta": true,
           "message": {"role": "user", "content": text}})
}

fn task_notification() -> Value {
    json!({"type": "user", "isSidechain": false,
           "origin": {"kind": "task-notification"},
           "message": {"role": "user",
                       "content": "<task-notification><status>completed</status></task-notification>"}})
}

fn tool_use(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "assistant", "isSidechain": false,
           "message": {"role": "assistant",
                       "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
}

fn bash(id: &str, command: &str) -> Value {
    tool_use(id, "Bash", json!({"command": command}))
}

fn result(id: &str, content: Value, is_error: bool) -> Value {
    json!({"type": "user", "isSidechain": false,
           "message": {"role": "user", "content": [
               {"type": "tool_result", "tool_use_id": id, "content": content,
                "is_error": is_error}]}})
}

fn deny_text(tool: &str) -> String {
    format!("PreToolUse:{tool} hook error: blastguard: {MARK} を削除するので Deny。{HINT}")
}

/// A gate deny of `tool`: the call and its refused result.
fn deny_of(id: &str, tool: &str) -> Vec<Value> {
    let input = if tool == "Bash" {
        json!({"command": "rm -rf /somewhere"})
    } else {
        json!({"file_path": "/somewhere/a", "old_string": "a", "new_string": "b"})
    };
    let text = deny_text(tool);
    let mut r = result(id, json!(text), true);
    r["toolUseResult"] = json!(format!("Error: {text}"));
    r["toolDenialKind"] = json!("permission-rule");
    vec![tool_use(id, tool, input), r]
}

fn deny() -> Vec<Value> {
    deny_of("t1", "Bash")
}

fn call(id: &str, command: &str, ok: bool) -> Vec<Value> {
    let out = if ok {
        "ok"
    } else {
        "Exit code 2\nerror: refused"
    };
    vec![bash(id, command), result(id, json!(out), !ok)]
}

/// One human prompt followed by `parts`.
fn turn(parts: &[Vec<Value>]) -> Vec<Value> {
    let mut v = vec![prompt("作業を進めて")];
    for p in parts {
        v.extend(p.iter().cloned());
    }
    v
}

fn jsonl(lines: &[Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

// ---- runner

struct Fx {
    repo: TempPlace,
    state: TempPlace,
    home: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let repo = TempPlace::new("fde-c2-repo-");
        git(&repo.path, &["init", "-q"]);
        Fx {
            repo,
            state: TempPlace::new("fde-c2-state-"),
            home: TempPlace::new("fde-c2-home-"),
        }
    }

    fn write(&self, content: &str) -> String {
        let p = self.home.path.join("transcript.jsonl");
        fs::write(&p, content).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn run_raw(&self, transcript: Option<&str>, active: bool) -> Output {
        let mut p = json!({
            "session_id": TEST_SESSION_ID,
            "stop_hook_active": active,
            "hook_event_name": "Stop",
            "cwd": self.repo.path,
        });
        if let Some(t) = transcript {
            p["transcript_path"] = json!(t);
        }
        run_stop_gate(&self.repo.path, &self.state.path, &self.home.path, &p)
    }

    fn run(&self, lines: &[Value], active: bool) -> Output {
        let t = self.write(&jsonl(lines));
        self.run_raw(Some(&t), active)
    }
}

fn run_stop_gate(cwd: &Path, state: &Path, home: &Path, payload: &Value) -> Output {
    let mut child = Command::new(fde_bin())
        .current_dir(cwd)
        .arg("stop-gate")
        .env("HOME", home)
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde stop-gate");
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes());
    child.wait_with_output().expect("wait fde stop-gate")
}

// ---- assertions

/// stdout is exactly one JSON value.
fn one_json(out: &Output) -> Value {
    assert_eq!(code(out), Some(0), "exit 0: {}", show(out));
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON value ({e}): {}", show(out)))
}

fn assert_deny_block(out: &Output) -> String {
    let v = one_json(out);
    assert_eq!(v["decision"], "block", "must block: {}", show(out));
    let reason = v["reason"].as_str().expect("reason").to_owned();
    assert!(reason.contains(MARK), "summarises the deny: {reason}");
    assert!(
        reason.contains("backlog add --untestable"),
        "names backlog add --untestable: {reason}"
    );
    assert!(
        reason.contains("fde pending add"),
        "names fde pending add: {reason}"
    );
    reason
}

fn assert_silent(out: &Output) {
    assert_eq!(code(out), Some(0), "exit 0: {}", show(out));
    assert!(
        stdout(out).trim().is_empty(),
        "stdout must be empty: {}",
        show(out)
    );
}

fn assert_visible_undetermined(out: &Output) {
    let v = one_json(out);
    assert!(v.get("decision").is_none(), "must not block: {}", show(out));
    let msg = v["systemMessage"]
        .as_str()
        .unwrap_or_else(|| panic!("systemMessage expected: {}", show(out)));
    assert!(msg.contains(UNDETERMINED), "says {UNDETERMINED}: {msg}");
}

// ---- block: a deny nobody followed up

// ---- RED repro for backlog 4659370e (DoD-C6, 2026-12-28)
//
// C2 decides "filed" from the whole Bash call's success, so a `backlog add`
// whose failure is hidden by `| tail`, `|| true` or `; echo` still counts as
// filed. The transcript here records the call as a SUCCESS (the pipeline / the
// `|| true` / the trailing echo exit 0), which is exactly how a failed add
// looks when masked. Desired: a masked add is NOT a follow-up, so the turn is
// still blocked.
// Written by a test author who did not write the implementation.
// Proves: those three spellings do not clear the deny. Does not prove: that an
// unmasked successful add still clears it (existing tests cover that).

#[test]
#[ignore = "RED(4659370e): C2 counts a masked backlog add as filed"]
fn backlog_add_piped_to_tail_does_not_count_as_filed() {
    let f = Fx::new();
    let lines = turn(&[
        deny(),
        call(
            "t2",
            "backlog add --untestable \"理由\" --title t | tail -1",
            true,
        ),
    ]);
    assert_deny_block(&f.run(&lines, false));
}

#[test]
#[ignore = "RED(4659370e): C2 counts a masked backlog add as filed"]
fn backlog_add_with_or_true_does_not_count_as_filed() {
    let f = Fx::new();
    let lines = turn(&[
        deny(),
        call(
            "t2",
            "backlog add --untestable \"理由\" --title t || true",
            true,
        ),
    ]);
    assert_deny_block(&f.run(&lines, false));
}

#[test]
#[ignore = "RED(4659370e): C2 counts a masked backlog add as filed"]
fn backlog_add_followed_by_echo_does_not_count_as_filed() {
    let f = Fx::new();
    let lines = turn(&[
        deny(),
        call(
            "t2",
            "backlog add --untestable \"理由\" --title t; echo done",
            true,
        ),
    ]);
    assert_deny_block(&f.run(&lines, false));
}
