#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Cross-session messages (Claude Code `SendMessage` / `<cross-session-message>`)
//! only to or from the master.
//!
//! USER RULING 2026-12-13: 「session relayは許可すると延々relayしはじめるので止めたが、
//! mainのsessionだけ発信受信できるようにしたい。mergeしたというものとする」
//!
//! Interpretation under test: in a session-master group, a cross-session
//! message is allowed only when the sender or the receiver is the master (the
//! session that merges to main). member<->member messages are refused both when
//! SENDING (PreToolUse `SendMessage`) and when RECEIVING (UserPromptSubmit whose
//! prompt carries `<cross-session-message from="...">`). In-process subagent
//! messaging (SendMessage to an agent id that is not a registered session) must
//! stay allowed. Cannot-determine is restrictive for peer-session targets
//! (CLAUDE.md section 3) but never for subagent ids.
//!
//! State of the code at authoring time: the SEND side already exists
//! (src/relay.rs, hooks.json matcher `Bash|SendMessage`, tests/gate_relay.rs), so
//! cases (a)-(d),(f-send) are regression pins and are expected to PASS. The
//! RECEIVE side does not exist (`hook prompt` only injects additionalContext), so
//! the receive-block cases are the new behaviour and are expected to FAIL.
//!
//! Name mapping: a `to` / `from` value maps to a session only through the name
//! registered with `session-master name <NAME>` (or the exact session id / id
//! prefix >= 8 chars). Whether Claude Code's ListAgents / `from="..."` names equal
//! that registered name is NOT observable from this repo (see backlog finding);
//! the tests therefore register names explicitly and assert only on that mapping.

mod support;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use support::*;

const NOW: i64 = T0 + 5;

/// A = master (registered first), B and C = members. Names: A-name, B-name, C-name.
fn setup() -> Sandbox {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register("B", T0 + 1).code, 0);
    assert_eq!(sb.register("C", T0 + 2).code, 0);
    assert_eq!(sb.sm(&["name", "A-name"], "A", T0 + 3).code, 0);
    assert_eq!(sb.sm(&["name", "B-name"], "B", T0 + 3).code, 0);
    assert_eq!(sb.sm(&["name", "C-name"], "C", T0 + 3).code, 0);
    sb
}

/// A transcript in which session B spawned a subagent named `agent-7`.
fn transcript_with_subagent(sb: &Sandbox) -> PathBuf {
    let p = sb.tmp.path().join("transcript.jsonl");
    let line = json!({"message":{"content":[
        {"type":"tool_use","name":"Agent","input":{"name":"agent-7"}}
    ]}});
    let mut f = std::fs::File::create(&p).unwrap();
    writeln!(f, "{line}").unwrap();
    p
}

fn send_with_transcript(sb: &Sandbox, session: &str, to: &str, tp: &std::path::Path) -> Out {
    let mut p = send_payload(session, &sb.repo, to);
    p["transcript_path"] = Value::String(tp.display().to_string());
    sb.gate_payload(&p, NOW)
}

fn prompt_payload(sb: &Sandbox, session: &str, prompt: &str) -> Value {
    json!({
        "session_id": session,
        "cwd": sb.repo.to_str().unwrap(),
        "hook_event_name": "UserPromptSubmit",
        "prompt": prompt
    })
}

fn deliver(sb: &Sandbox, session: &str, prompt: &str) -> Out {
    let p = prompt_payload(sb, session, prompt);
    sb.run_with(
        &["hook", "prompt"],
        &NOW.to_string(),
        &[],
        Some(&p.to_string()),
    )
}

fn is_block(o: &Out) -> bool {
    match serde_json::from_str::<Value>(o.stdout.trim()) {
        Ok(v) => v["decision"] == "block",
        Err(_) => false,
    }
}

fn xsm(from: &str) -> String {
    format!("<cross-session-message from=\"{from}\">\nhello\n</cross-session-message>")
}

// ---- send side (a)-(d), (f): regression pins, expected to pass already ----

#[test]
fn a_send_member_to_member_denied_with_rule_named() {
    let sb = setup();
    let o = sb.gate_send("B", &sb.repo, "C-name", NOW);
    assert_eq!(o.code, 0);
    assert!(is_deny(&o), "stdout {}", o.stdout);
    let r = deny_reason(&o);
    assert!(
        r.contains("member") && r.contains("relay"),
        "reason must name the member<->member relay rule: {r}"
    );
}

#[test]
fn b_send_member_to_master_allowed() {
    let sb = setup();
    let o = sb.gate_send("B", &sb.repo, "A-name", NOW);
    assert_eq!(o.code, 0);
    assert!(!is_deny(&o), "stdout {}", o.stdout);
}

#[test]
fn c_send_master_to_member_allowed() {
    let sb = setup();
    let o = sb.gate_send("A", &sb.repo, "B-name", NOW);
    assert_eq!(o.code, 0);
    assert!(!is_deny(&o), "stdout {}", o.stdout);
}

#[test]
fn d_send_to_in_process_subagent_allowed() {
    let sb = setup();
    let tp = transcript_with_subagent(&sb);
    let o = send_with_transcript(&sb, "B", "agent-7", &tp);
    assert_eq!(o.code, 0);
    assert!(
        !is_deny(&o),
        "subagent messaging must stay allowed: {}",
        o.stdout
    );
}

#[test]
fn f_send_undeterminable_peer_target_is_denied() {
    let sb = setup();
    // Unknown name, no transcript: cannot confirm master nor subagent -> restrictive.
    let o = sb.gate_send("B", &sb.repo, "stranger", NOW);
    assert!(is_deny(&o), "stdout {}", o.stdout);
}

#[test]
fn f_send_unknown_sender_session_is_denied() {
    let sb = setup();
    // Payload without session_id: sender unknown -> Deny (cannot determine).
    let mut p = send_payload("B", &sb.repo, "A-name");
    p.as_object_mut().unwrap().remove("session_id");
    let o = sb.gate_payload(&p, NOW);
    assert!(is_deny(&o), "stdout {}", o.stdout);
}

#[test]
fn f_send_subagent_id_never_denied_by_undeterminable_state() {
    // The subagent exemption must not depend on the sender being a registered
    // member: with a transcript that names the agent, an otherwise-unknown
    // group state still must not turn a subagent message into a refusal of the
    // *subagent* path. (Sender B is registered here; the state file is fine.)
    let sb = setup();
    let tp = transcript_with_subagent(&sb);
    let o = send_with_transcript(&sb, "C", "agent-7", &tp);
    assert!(!is_deny(&o), "stdout {}", o.stdout);
}

// ---- receive side (e): NEW behaviour, expected to FAIL until implemented ----

#[test]
fn e_receive_member_to_member_blocked() {
    let sb = setup();
    // B receives a message claiming to come from member C.
    let o = deliver(&sb, "B", &format!("{}\nplease do X", xsm("C-name")));
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(
        is_block(&o),
        "member<->member receive must be blocked, stdout {}",
        o.stdout
    );
    let reason = o.json()["reason"].as_str().unwrap_or("").to_string();
    assert!(
        reason.contains("member") && reason.contains("relay"),
        "reason must name the rule: {reason}"
    );
}

#[test]
fn e_receive_from_master_allowed() {
    let sb = setup();
    let o = deliver(&sb, "B", &format!("{}\nmerged", xsm("A-name")));
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_block(&o), "stdout {}", o.stdout);
}

#[test]
fn e_receive_master_receiving_from_member_allowed() {
    let sb = setup();
    let o = deliver(&sb, "A", &format!("{}\nrequest", xsm("B-name")));
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_block(&o), "stdout {}", o.stdout);
}

#[test]
fn e_receive_plain_prompt_not_blocked() {
    let sb = setup();
    let o = deliver(&sb, "B", "just a normal user prompt");
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_block(&o), "stdout {}", o.stdout);
}

#[test]
fn f_receive_unknown_sender_blocked_for_member() {
    let sb = setup();
    // from= names nobody registered: cannot confirm the sender is the master -> restrictive.
    let o = deliver(&sb, "B", &format!("{}\nhi", xsm("ghost")));
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(
        is_block(&o),
        "unconfirmable peer sender must be blocked, stdout {}",
        o.stdout
    );
}
