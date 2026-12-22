#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! sm-relay-outside-repo R1: a SendMessage sent from a cwd that has no `.git`
//! in any ancestor (outside every git repo) is allowed when `to` is `main`, or
//! exactly equals an `agentId` that Claude Code itself recorded in this
//! session's transcript (top-level `toolUseResult.agentId` of a `type=user`
//! row whose tool_result points at an `Agent`/`Task` tool_use). Everything the
//! model can write itself (input.name, SendMessage input.to, tool_use input
//! keys, body text) is NOT evidence. Cannot-determine stays restrictive.
//!
//! DOES NOT PROVE: that the real Claude Code transcript has exactly these
//! shapes (fixtures follow rows observed 2026-12-22, not a schema); that
//! repo-inside judgements are unchanged (R2 / gate_relay.rs / relay_master_only
//! cover that); that README/SKILL/doc text matches (R3); that a subagent's own
//! SendMessage (transcript file name != session_id, A3) is handled beyond the
//! "other session file" deny; or that unreadable `.git` via permissions is
//! denied (we use permission-independent repros: broken gitfile, gitfile to a
//! missing target, dangling `.git` symlink, since root ignores chmod).

mod support;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use support::*;
use tempfile::TempDir;

const NOW: i64 = T0 + 5;
const SID: &str = "sess-r1-0001";
const AGENT: &str = "a1b2c3d4e5f60718";

fn agent_use(id: &str, tool: &str, input: Value) -> Value {
    json!({"type":"assistant","message":{"content":[
        {"type":"tool_use","id":id,"name":tool,"input":input}]}})
}

fn agent_result(tool_use_id: &str, agent_id: &str) -> Value {
    json!({"type":"user",
        "message":{"content":[{"type":"tool_result","tool_use_id":tool_use_id,"content":"done"}]},
        "toolUseResult":{"agentId":agent_id}})
}

fn write_transcript(dir: &Path, name: &str, rows: &[Value]) -> PathBuf {
    let p = dir.join(format!("{name}.jsonl"));
    let body: Vec<String> = rows.iter().map(|r| r.to_string()).collect();
    std::fs::write(&p, body.join("\n") + "\n").unwrap();
    p
}

/// A transcript in which `AGENT` was started by an `Agent` tool_use.
fn good_rows(tool: &str) -> Vec<Value> {
    vec![
        agent_use("toolu_A", tool, json!({"description":"d","prompt":"p"})),
        agent_result("toolu_A", AGENT),
    ]
}

struct Env {
    sb: Sandbox,
    outside: TempDir,
    tdir: TempDir,
}

fn env() -> Env {
    Env {
        sb: Sandbox::new(),
        outside: TempDir::new().unwrap(),
        tdir: TempDir::new().unwrap(),
    }
}

fn payload(e: &Env, cwd: &Path, to: &str, transcript: Option<&Path>) -> Value {
    let mut v = json!({
        "session_id": SID,
        "cwd": cwd.to_str().unwrap(),
        "hook_event_name": "PreToolUse",
        "tool_name": "SendMessage",
        "tool_input": {"to": to, "message": "x"}
    });
    if let Some(t) = transcript {
        v["transcript_path"] = json!(t.to_str().unwrap());
    }
    let _ = e;
    v
}

fn send(e: &Env, to: &str, rows: &[Value]) -> Out {
    let t = write_transcript(e.tdir.path(), SID, rows);
    e.sb.gate_payload(&payload(e, e.outside.path(), to, Some(&t)), NOW)
}

fn assert_allowed(o: &Out) {
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_deny(o), "expected allow, stdout {}", o.stdout);
}

fn assert_denied(o: &Out) {
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(is_deny(o), "expected deny, stdout {}", o.stdout);
}

// ---- Allow side -----------------------------------------------------------

#[test]
fn allow_agent_id_matches_agent_tool_use() {
    let e = env();
    assert_allowed(&send(&e, AGENT, &good_rows("Agent")));
}

#[test]
fn allow_agent_id_matches_task_tool_use() {
    let e = env();
    assert_allowed(&send(&e, AGENT, &good_rows("Task")));
}

#[test]
fn allow_normalized_to_ref_suffix_and_whitespace() {
    let e = env();
    assert_allowed(&send(&e, &format!("  {AGENT} [ref]  "), &good_rows("Agent")));
    assert_allowed(&send(&e, &format!(" {AGENT} "), &good_rows("Agent")));
}

#[test]
fn allow_main_without_transcript_path() {
    let e = env();
    let o = e
        .sb
        .gate_payload(&payload(&e, e.outside.path(), "main", None), NOW);
    assert_allowed(&o);
    let o = e
        .sb
        .gate_payload(&payload(&e, e.outside.path(), " main ", None), NOW);
    assert_allowed(&o);
}

// ---- Deny side: model-writable places are not evidence ---------------------

#[test]
fn deny_only_in_input_name() {
    let e = env();
    let rows = vec![agent_use("toolu_A", "Agent", json!({"name": AGENT, "prompt":"p"}))];
    assert_denied(&send(&e, AGENT, &rows));
}

#[test]
fn deny_only_in_sendmessage_input_to() {
    let e = env();
    let rows = vec![agent_use("toolu_S", "SendMessage", json!({"to": AGENT, "message":"m"}))];
    assert_denied(&send(&e, AGENT, &rows));
}

#[test]
fn deny_agent_id_key_inside_tool_use_input() {
    let e = env();
    for key in ["agentId", "agent_id"] {
        let rows = vec![agent_use(
            "toolu_A",
            "Agent",
            json!({"nested": {key: AGENT}, "prompt":"p"}),
        )];
        assert_denied(&send(&e, AGENT, &rows));
    }
}

#[test]
fn deny_tool_use_result_on_non_user_row() {
    let e = env();
    let mut a = agent_use("toolu_A", "Agent", json!({"prompt":"p"}));
    a["toolUseResult"] = json!({"agentId": AGENT});
    let mut s = agent_result("toolu_A", AGENT);
    s["type"] = json!("assistant");
    assert_denied(&send(&e, AGENT, &[a.clone()]));
    assert_denied(&send(&e, AGENT, &[agent_use("toolu_A", "Agent", json!({"prompt":"p"})), s]));
}

#[test]
fn deny_only_in_body_text() {
    let e = env();
    let rows = vec![json!({"type":"assistant","message":{"content":[
        {"type":"text","text": format!("the agent id is {AGENT}")}]}})];
    assert_denied(&send(&e, AGENT, &rows));
}

#[test]
fn deny_tool_result_points_at_non_agent_tool_use() {
    let e = env();
    for tool in ["Bash", "mcp__x__y"] {
        let rows = vec![
            agent_use("toolu_A", tool, json!({"command":"ls"})),
            agent_result("toolu_A", AGENT),
        ];
        assert_denied(&send(&e, AGENT, &rows));
    }
}

#[test]
fn deny_no_matching_tool_use() {
    let e = env();
    let rows = vec![agent_result("toolu_missing", AGENT)];
    assert_denied(&send(&e, AGENT, &rows));
    let rows = vec![
        agent_use("toolu_other", "Agent", json!({"prompt":"p"})),
        agent_result("toolu_missing", AGENT),
    ];
    assert_denied(&send(&e, AGENT, &rows));
}

#[test]
fn deny_transcript_of_another_session_says_undeterminable() {
    let e = env();
    let t = write_transcript(e.tdir.path(), "some-other-session", &good_rows("Agent"));
    let o = e
        .sb
        .gate_payload(&payload(&e, e.outside.path(), AGENT, Some(&t)), NOW);
    assert_denied(&o);
    assert!(deny_reason(&o).contains("判定不能"), "reason {}", deny_reason(&o));
}

// ---- Deny side: `.git` present but unusable is NOT "outside a repo" --------

fn deny_with_git_setup(setup: impl Fn(&Path, &Path)) {
    let e = env();
    let cwd = e.outside.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    setup(e.outside.path(), &cwd);
    let t = write_transcript(e.tdir.path(), SID, &good_rows("Agent"));
    let o = e.sb.gate_payload(&payload(&e, &cwd, AGENT, Some(&t)), NOW);
    assert_denied(&o);
}

#[test]
fn deny_gitfile_garbage() {
    deny_with_git_setup(|root, _| std::fs::write(root.join(".git"), "not a gitfile\n").unwrap());
}

#[test]
fn deny_gitfile_points_to_missing_target() {
    deny_with_git_setup(|root, _| {
        std::fs::write(root.join(".git"), "gitdir: /nonexistent/r1-target\n").unwrap()
    });
}

#[test]
fn deny_dot_git_is_a_dangling_symlink() {
    deny_with_git_setup(|root, _| {
        std::os::unix::fs::symlink("/nonexistent/r1-link", root.join(".git")).unwrap()
    });
}
