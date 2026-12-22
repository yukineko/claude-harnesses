//! SendMessage judgement (SPEC §5.2): cross-session relays go to the master
//! only; member↔member is denied; a destination that cannot be confirmed as
//! the master or an in-session subagent is denied (restrictive side).
//!
//! Outside a git repo (no `.git` in any ancestor; `decide_outside_repo`) there
//! is no state, so only `main` and a subagent's `agentId` recorded by Claude Code in this session's own
//! transcript are allowed; anything else is Deny (判定不能).

use crate::state::State;
use serde_json::Value;
use std::io::BufRead;
use std::path::Path;

/// What the gate should do with a SendMessage.
#[derive(Debug, PartialEq, Eq)]
pub enum RelayDecision {
    Allow,
    Deny(String),
}

/// Strip a trailing ` [ref]` from a destination name.
pub fn normalize_to(to: &str) -> &str {
    let t = to.trim();
    if t.ends_with(']') {
        if let Some(pos) = t.rfind(" [") {
            return t[..pos].trim_end();
        }
    }
    t
}

/// Sessions of the group the destination names (by name, exact id, or an id
/// prefix of at least 8 characters).
fn matching_sessions<'a>(st: &'a State, to: &str) -> Vec<&'a String> {
    st.sessions
        .iter()
        .filter(|(id, s)| {
            s.name.as_deref() == Some(to)
                || id.as_str() == to
                || (to.len() >= 8 && id.starts_with(to))
        })
        .map(|(id, _)| id)
        .collect()
}

const ENVELOPE_OPEN: &str = "<cross-session-message";

/// `from` values of every `<cross-session-message ...>` envelope in a prompt.
/// `Err` when an envelope's `from="..."` cannot be parsed (cannot determine).
pub fn envelope_senders(prompt: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut rest = prompt;
    while let Some(pos) = rest.find(ENVELOPE_OPEN) {
        let after = &rest[pos + ENVELOPE_OPEN.len()..];
        let tag_end = after.find('>').unwrap_or(after.len());
        let tag = &after[..tag_end];
        let from = tag
            .find("from=\"")
            .and_then(|i| {
                let v = &tag[i + 6..];
                v.find('"').map(|j| v[..j].to_string())
            })
            .ok_or_else(|| "cross-session-message の from を読めない".to_string())?;
        out.push(from);
        rest = &after[tag_end..];
    }
    Ok(out)
}

/// Receive side (SPEC §5.2): is `from` confirmed to be the current master?
/// Only a name / id / id-prefix that resolves to master sessions only counts;
/// anything unresolvable is NOT confirmed (restrictive).
pub fn sender_is_master(st: &State, from: &str) -> bool {
    let from = normalize_to(from);
    let hits = matching_sessions(st, from);
    !hits.is_empty() && hits.iter().all(|id| st.is_master(id))
}

pub fn decide(st: &State, me: &str, to_raw: &str, transcript: Option<&Path>) -> RelayDecision {
    if st.is_master(me) {
        return RelayDecision::Allow;
    }
    let to = normalize_to(to_raw);
    if to == "main" {
        return RelayDecision::Allow;
    }
    let hits = matching_sessions(st, to);
    if !hits.is_empty() {
        if hits.iter().all(|id| st.is_master(id)) {
            return RelayDecision::Allow;
        }
        return RelayDecision::Deny(format!(
            "session-master: このセッション ({me}) は member。member 同士の relay は禁止。宛先は master のみ \
             （宛先 {to:?} は member）。master: {}。master に裁定・作業を頼むときは SendMessage で master 宛てに送るか、\
             `session-master request --kind relay --command <内容>` で master の queue に積む。",
            st.master_label()
        ));
    }
    match transcript {
        Some(p) => match transcript_knows(p, to) {
            Ok(true) => RelayDecision::Allow,
            Ok(false) => RelayDecision::Deny(unknown_reason(
                st,
                me,
                to,
                "transcript に該当 subagent が無い",
            )),
            Err(e) => RelayDecision::Deny(unknown_reason(st, me, to, &e)),
        },
        None => RelayDecision::Deny(unknown_reason(st, me, to, "transcript_path が無い")),
    }
}

fn unknown_reason(st: &State, me: &str, to: &str, why: &str) -> String {
    format!(
        "session-master: 宛先 {to:?} が master でも自セッションの subagent でもあると確かめられない（判定不能: {why}）ので Deny。\
         このセッション ({me}) は member。master: {}。宛先名は `session-master name <NAME>` で登録される。\
         master へ依頼するなら `session-master request --kind relay --command <内容>`。",
        st.master_label()
    )
}

/// SendMessage from a cwd OUTSIDE every git repo (`group::LocateError::NotFound`
/// only). There is no state / master to consult, so only two destinations are
/// confirmed: `main`, and an `agentId` that Claude Code itself recorded in this
/// session's transcript (`<session_id>.jsonl`): the top-level
/// `toolUseResult.agentId` of a `type=user` row whose tool_result
/// `tool_use_id` points at an `Agent` / `Task` tool_use of the same transcript.
/// Anything the model can write (input.name, tool_use input, body text) is not
/// evidence. Everything else — including an unreadable transcript — is Deny.
pub fn decide_outside_repo(
    session_id: &str,
    to_raw: &str,
    transcript: Option<&Path>,
) -> RelayDecision {
    let to = normalize_to(to_raw);
    if to == "main" {
        return RelayDecision::Allow;
    }
    let deny = |why: &str| {
        RelayDecision::Deny(format!(
            "session-master gate: git repo が見つからない（repo の外。cwd の祖先に .git が無い）場所からの SendMessage で、宛先 {to:?} を \
             自セッションの subagent と確かめられない（判定不能: {why}）ので Deny。\
             repo の外で通るのは `main` 宛てと、自セッションの transcript に Claude Code が記録した agentId 宛てだけ。"
        ))
    };
    let Some(path) = transcript else {
        return deny("transcript_path が無い");
    };
    let expect = format!("{session_id}.jsonl");
    if path.file_name().and_then(|n| n.to_str()) != Some(expect.as_str()) {
        return deny(&format!(
            "transcript {} のファイル名が {expect} でない",
            path.display()
        ));
    }
    match outside_transcript_knows(path, to) {
        Ok(true) => RelayDecision::Allow,
        Ok(false) => deny("transcript に Claude Code が記録した agentId として無い"),
        Err(e) => deny(&e),
    }
}

fn content_blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v.get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn outside_transcript_knows(path: &Path, to: &str) -> Result<bool, String> {
    let f = std::fs::File::open(path)
        .map_err(|e| format!("transcript {} を開けない ({e})", path.display()))?;
    let mut agent_uses: Vec<String> = Vec::new();
    let mut result_ids: Vec<String> = Vec::new();
    for line in std::io::BufReader::new(f).lines() {
        let line = line.map_err(|e| format!("transcript {} を読めない ({e})", path.display()))?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        for b in content_blocks(&v) {
            let is_agent_use = b.get("type").and_then(Value::as_str) == Some("tool_use")
                && matches!(
                    b.get("name").and_then(Value::as_str),
                    Some("Agent" | "Task")
                );
            if is_agent_use {
                if let Some(id) = b.get("id").and_then(Value::as_str) {
                    agent_uses.push(id.to_string());
                }
            }
        }
        if v.get("type").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let aid = v
            .get("toolUseResult")
            .and_then(|t| t.get("agentId"))
            .and_then(Value::as_str);
        if aid != Some(to) {
            continue;
        }
        for b in content_blocks(&v) {
            if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                if let Some(id) = b.get("tool_use_id").and_then(Value::as_str) {
                    result_ids.push(id.to_string());
                }
            }
        }
    }
    Ok(result_ids.iter().any(|r| agent_uses.contains(r)))
}

/// Does the session transcript name `to` as one of its subagents?
fn transcript_knows(path: &Path, to: &str) -> Result<bool, String> {
    let f = std::fs::File::open(path)
        .map_err(|e| format!("transcript {} を開けない ({e})", path.display()))?;
    for line in std::io::BufReader::new(f).lines() {
        let line = line.map_err(|e| format!("transcript {} を読めない ({e})", path.display()))?;
        if !line.contains(to) {
            continue;
        }
        // A line that is not JSON cannot name anything structurally.
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if value_knows(&v, to) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn value_knows(v: &Value, to: &str) -> bool {
    match v {
        Value::Object(m) => {
            for k in ["agentId", "agent_id"] {
                if m.get(k).and_then(Value::as_str) == Some(to) {
                    return true;
                }
            }
            let is_agent_use = m.get("type").and_then(Value::as_str) == Some("tool_use")
                && matches!(
                    m.get("name").and_then(Value::as_str),
                    Some("Agent" | "Task")
                );
            if is_agent_use
                && m.get("input")
                    .and_then(|i| i.get("name"))
                    .and_then(Value::as_str)
                    == Some(to)
            {
                return true;
            }
            m.values().any(|x| value_knows(x, to))
        }
        Value::Array(a) => a.iter().any(|x| value_knows(x, to)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ref_suffix() {
        assert_eq!(normalize_to("worker [abc123]"), "worker");
        assert_eq!(normalize_to("worker"), "worker");
    }

    #[test]
    fn agent_tool_use_name_is_known() {
        let v: Value = serde_json::json!({"message":{"content":[{"type":"tool_use","name":"Agent","input":{"name":"w1"}}]}});
        assert!(value_knows(&v, "w1"));
        assert!(!value_knows(&v, "w2"));
    }
}
