//! Ratification by an AskUserQuestion approval (user ruling 2026-12-11:
//! 「Askだけで十分」 — the human's answer to the Ask is the ratification; the
//! human is not made to type `! fde ratify` as well).
//!
//! Two halves:
//!
//! * [`record`] — `fde ask-record`, a PostToolUse hook on `AskUserQuestion`.
//!   It reads the hook payload and, for every question whose text carries the
//!   marker `[fde-ratify <state_key> <fingerprint>]` and whose answer in
//!   `tool_response.answers` is exactly [`APPROVE_LABEL`], writes
//!   `<state_dir>/targets/<state_key>/ask-approval.json`. Anything else writes
//!   nothing: no file means no approval, which is the restrictive side. The
//!   hook always exits 0 because it judges nothing by itself — the consumer
//!   ([`crate::ratify::ratify_by_ask`]) reads the *absence* of the file as
//!   "not approved", never as approved.
//! * [`crate::ratify::ratify_by_ask`] — `fde ratify --by-ask`, which the model
//!   may run; it ratifies only on a recorded approval whose fingerprint equals
//!   the registered spec's current one, and consumes it.
//!
//! What this does NOT prove (unmeasured): that the payload's
//! `tool_response.answers` can only come from the human. The answers are
//! produced by Claude Code's permission component, which also copies them into
//! `tool_input.answers`; a model that pre-filled them in its own call (as the
//! transcript records it) is refused here, and the gate denies any Bash that
//! names `ask-record` (so the model cannot feed a forged payload through the
//! command line), but a spawn that does not spell `ask-record` in the command
//! text is not detected by the gate.

use std::path::Path;

use harness_core::verdict::Determination;
use serde_json::Value;

use crate::state;

/// The exact option label that approves. Free text ("Other") never matches
/// unless it is exactly this string; no trimming.
pub const APPROVE_LABEL: &str = "批准する";

/// File, under the target's state dir, holding the recorded approval.
pub const ASK_APPROVAL_FILE: &str = "ask-approval.json";

const MARKER_PREFIX: &str = "[fde-ratify ";
const SCHEMA: u32 = 1;

/// A recorded Ask approval of one spec fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskApproval {
    pub schema: u32,
    /// SHA-256 (lowercase hex) of the spec bytes the human approved.
    pub fingerprint: String,
    /// The Claude Code session the answer came from ("" when absent).
    pub session_id: String,
    /// Unix seconds when the hook recorded it.
    pub recorded_at: u64,
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Every `(state_key, fingerprint)` marker in `question`.
fn markers(question: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(MARKER_PREFIX) {
        rest = &rest[i + MARKER_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        let words: Vec<&str> = rest[..end].split(' ').collect();
        if let [key, fp] = words.as_slice() {
            if is_hex64(key) && is_hex64(fp) {
                out.push(((*key).to_string(), (*fp).to_string()));
            }
        }
        rest = &rest[end..];
    }
    out
}

/// The approvals a hook payload carries, or a reason it carries none.
fn approvals(payload: &str) -> Result<(String, Vec<(String, String)>), String> {
    let v: Value =
        serde_json::from_str(payload).map_err(|e| format!("unparseable payload: {e}"))?;
    if v.get("tool_name").and_then(Value::as_str) != Some("AskUserQuestion") {
        return Err("tool_name is not AskUserQuestion".into());
    }
    // An answer the model wrote into its own tool call is not the human's.
    // Claude Code itself copies the human's answers into `tool_input.answers`
    // before PostToolUse (observed 2026-12-11), so a filled field alone does
    // not tell who wrote it: the model's original call, as the transcript
    // recorded it, must carry no answers. Unverifiable = not recorded.
    if !is_empty_answers(v.pointer("/tool_input/answers")) {
        model_input_has_no_answers(&v)?;
    }
    let answers = v
        .pointer("/tool_response/answers")
        .and_then(Value::as_object)
        .ok_or("tool_response.answers is absent or not an object")?;
    let session = v
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut found = Vec::new();
    for (question, answer) in answers {
        if answer.as_str() == Some(APPROVE_LABEL) {
            found.extend(markers(question));
        }
    }
    Ok((session, found))
}

fn is_empty_answers(a: Option<&Value>) -> bool {
    match a {
        None | Some(Value::Null) => true,
        Some(Value::Object(m)) => m.is_empty(),
        Some(_) => false,
    }
}

/// `Ok(())` only when the transcript holds the model's `tool_use` with the
/// payload's `tool_use_id` and its input carries no answers.
fn model_input_has_no_answers(v: &Value) -> Result<(), String> {
    let path = v.get("transcript_path").and_then(Value::as_str).ok_or(
        "tool_input carries answers and the payload has no transcript_path to check who wrote them",
    )?;
    let id = v.get("tool_use_id").and_then(Value::as_str).ok_or(
        "tool_input carries answers and the payload has no tool_use_id to check who wrote them",
    )?;
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the transcript {path}: {e}"))?;
    for line in text.lines() {
        let Ok(d) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if d.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(content) = d.pointer("/message/content").and_then(Value::as_array) else {
            continue;
        };
        for c in content {
            if c.get("type").and_then(Value::as_str) == Some("tool_use")
                && c.get("id").and_then(Value::as_str) == Some(id)
            {
                return if is_empty_answers(c.pointer("/input/answers")) {
                    Ok(())
                } else {
                    Err("the model's own AskUserQuestion call pre-filled the answers".into())
                };
            }
        }
    }
    Err(format!(
        "tool_input carries answers and the transcript {path} has no tool_use {id} to check who wrote them"
    ))
}

fn now_secs() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// `fde ask-record`: record the approvals in `payload`. Returns the notes to
/// print on stderr (what was recorded, or why nothing was). Never fails the
/// hook; an unrecorded approval is only ever a missing one.
pub fn record(payload: &str, state_dir: &Path) -> Vec<String> {
    let (session, found) = match approvals(payload) {
        Ok(x) => x,
        Err(why) => return vec![format!("fde ask-record: nothing recorded: {why}")],
    };
    let mut notes = Vec::new();
    for (key, fp) in found {
        if !crate::ratify::is_registered_key(state_dir, &key) {
            notes.push(format!(
                "fde ask-record: nothing recorded for {key}: no registered target has this state key"
            ));
            continue;
        }
        let Some(at) = now_secs() else {
            notes.push("fde ask-record: nothing recorded: the clock is unreadable".into());
            continue;
        };
        let a = AskApproval {
            schema: SCHEMA,
            fingerprint: fp,
            session_id: session.clone(),
            recorded_at: at,
        };
        let path = state::target_dir(state_dir, &key).join(ASK_APPROVAL_FILE);
        match state::write_json_atomic(&path, &a) {
            Determination::Known(()) => notes.push(format!(
                "fde ask-record: recorded the Ask approval for {key}"
            )),
            Determination::Undetermined(why) => notes.push(format!(
                "fde ask-record: nothing recorded for {key}: {}",
                why.as_str()
            )),
        }
    }
    notes
}

/// Read the recorded approval of `state_key`: `Known(None)` when there is none.
pub fn read(state_dir: &Path, state_key: &str) -> Determination<Option<AskApproval>> {
    let path = state::target_dir(state_dir, state_key).join(ASK_APPROVAL_FILE);
    match std::fs::read(&path) {
        Ok(b) => match serde_json::from_slice::<AskApproval>(&b) {
            Ok(a) if a.schema == SCHEMA => Determination::Known(Some(a)),
            Ok(a) => Determination::undetermined(format!(
                "{}: unknown schema {}",
                path.display(),
                a.schema
            )),
            Err(e) => Determination::undetermined(format!("{}: unparseable: {e}", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::Known(None),
        Err(e) => Determination::undetermined(format!("cannot read {}: {e}", path.display())),
    }
}
