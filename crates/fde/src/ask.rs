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
//! text is not detected by the gate (nor is one spelled with a variable,
//! command substitution or glob the gate cannot resolve).
//!
//! The proof asked of every payload (fde-fix1 R3, whether `tool_input.answers`
//! is filled, empty or absent): the payload's `transcript_path` is readable,
//! holds an assistant `AskUserQuestion` tool_use with the payload's
//! `tool_use_id`, whose input has no answers and whose `questions` include
//! every answered question text. It does NOT prove that the transcript file
//! itself is genuine: a model that can write the file `transcript_path` names
//! can forge the proof (open, see docs/DESIGN-fde-autonomous-run.md).

use std::path::Path;

use harness_core::verdict::Determination;
use serde_json::Value;

use crate::state;

/// The exact option label that approves. Free text ("Other") never matches
/// unless it is exactly this string; no trimming.
pub const APPROVE_LABEL: &str = "批准する";

/// The exact option label of the final confirmation (ruling S6). Free text
/// never matches unless it is exactly this string; no trimming.
pub const ACCEPT_LABEL: &str = "同意する";

/// File, under the target's state dir, holding the last answer to the final
/// confirmation question.
pub const ACCEPT_FILE: &str = "accept-answer.json";

/// The exact option label that approves removing a registration.
pub const FORGET_LABEL: &str = "削除する";

/// File, under the target's state dir, holding the recorded removal approval.
pub const FORGET_APPROVAL_FILE: &str = "forget-approval.json";

const FORGET_MARKER_PREFIX: &str = "[fde-forget ";

/// File, under the target's state dir, holding the recorded approval.
pub const ASK_APPROVAL_FILE: &str = "ask-approval.json";

const MARKER_PREFIX: &str = "[fde-ratify ";
const SCHEMA: u32 = 2;
/// Approvals of schema 1 approved the whole spec in one answer; since the
/// per-item ruling (2026-12-11) they approve nothing.
const LEGACY_SCHEMA: u32 = 1;

/// A recorded Ask approval of one spec fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskApproval {
    pub schema: u32,
    /// SHA-256 (lowercase hex) of the spec bytes the human approved.
    pub fingerprint: String,
    /// The Claude Code session the answer came from ("" when absent).
    pub session_id: String,
    /// Unix seconds when the hook recorded the first item of this approval.
    pub recorded_at: u64,
    /// The spec items (`[[requirement]]` / `[[assumption]]` ids) the human
    /// approved, one Ask question each (user ruling 2026-12-11), sorted.
    #[serde(default)]
    pub items: Vec<String>,
    /// SHA-256 of the registration file the approval was given under (see
    /// [`crate::ratify::registration_fingerprint`]); empty matches nothing.
    #[serde(default)]
    pub registration: String,
}

fn is_item_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Every `[[requirement]]` and `[[assumption]]` id of the spec `bytes`: the
/// items each of which needs its own Ask approval.
pub fn spec_items(bytes: &[u8]) -> Determination<Vec<String>> {
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => return Determination::undetermined(format!("the spec is not UTF-8: {e}")),
    };
    let doc: toml::Value = match toml::from_str(text) {
        Ok(v) => v,
        Err(e) => return Determination::undetermined(format!("the spec is not TOML: {e}")),
    };
    let mut items = Vec::new();
    for table in ["requirement", "assumption"] {
        let Some(entries) = doc.get(table) else {
            continue;
        };
        let Some(arr) = entries.as_array() else {
            return Determination::undetermined(format!(
                "the spec's `{table}` is not an array of tables"
            ));
        };
        for e in arr {
            match e.get("id").and_then(toml::Value::as_str) {
                Some(id) if is_item_id(id) => items.push(id.to_string()),
                other => {
                    let seen = match other {
                        Some(id) => format!("id {id:?}"),
                        None => "no string `id`".to_string(),
                    };
                    return Determination::undetermined(format!(
                        "a spec [[{table}]] has no usable `id` ({seen}; only letters, digits, \
                         `.`, `_`, `-` are allowed; the id is needed to ask for it)"
                    ));
                }
            }
        }
    }
    if items.is_empty() {
        return Determination::undetermined(
            "the spec has no [[requirement]] or [[assumption]] to approve",
        );
    }
    Determination::known(items)
}

pub(crate) fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Every `(state_key, fingerprint, item)` marker in `question`. The old
/// item-less form `[fde-ratify <key> <fp>]` is not a marker any more.
fn markers(question: &str) -> Vec<Marker> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(MARKER_PREFIX) {
        rest = &rest[i + MARKER_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        let words: Vec<&str> = rest[..end].split(' ').collect();
        if let [key, fp, item] = words.as_slice() {
            if is_hex64(key) && is_hex64(fp) && is_item_id(item) {
                out.push(((*key).to_string(), (*fp).to_string(), (*item).to_string()));
            }
        }
        rest = &rest[end..];
    }
    out
}

/// Lifetime of a push grant, in seconds. Fixed in code: no env var, payload
/// field or flag sets it.
pub const PUSH_GRANT_TTL_SECS: u64 = 3600;

/// The only answer label that issues a push grant (a `批准する` answer never does).
pub const PUSH_GRANT_LABEL: &str = "push を許可する";

const PUSH_GRANT_PREFIX: &str = "[push-grant ";

/// `(remote_url, remote_ref, sha)` of one `[push-grant <url> <ref> <sha>]`
/// marker. An all-zero sha means "delete this ref".
type PushGrant = (String, String, String);

#[derive(serde::Serialize)]
struct PushGrantFile<'a> {
    remote_url: &'a str,
    remote_ref: &'a str,
    sha: &'a str,
    issued_at: u64,
    expires_at: u64,
    session_id: &'a str,
}

fn is_sha40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_grantable_ref(r: &str) -> bool {
    r == "refs/heads/main"
}

/// Every well-formed push-grant marker in `question`; malformed ones are skipped.
fn push_grant_markers(question: &str) -> Vec<PushGrant> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(PUSH_GRANT_PREFIX) {
        rest = &rest[i + PUSH_GRANT_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        let words: Vec<&str> = rest[..end].split(' ').collect();
        if let [url, rref, sha] = words.as_slice() {
            if !url.is_empty() && is_grantable_ref(rref) && is_sha40(sha) {
                out.push(((*url).to_string(), (*rref).to_string(), (*sha).to_string()));
            }
        }
        rest = &rest[end..];
    }
    out
}

/// Write the grant file of one marker under `<home>/.fde/push-grants/`.
fn write_push_grant(
    grant: &PushGrant,
    session: &str,
    home: Option<&Path>,
    now: Option<u64>,
) -> String {
    use sha2::{Digest, Sha256};
    let (url, rref, sha) = grant;
    let Some(now) = now else {
        return "fde ask-record: no push grant written: the clock is unreadable".into();
    };
    let Some(home) = home else {
        return "fde ask-record: no push grant written: the account home is undeterminable".into();
    };
    let digest: String = Sha256::digest(rref.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let path = home
        .join(".fde")
        .join("push-grants")
        .join(format!("{sha}-{digest}.json"));
    let file = PushGrantFile {
        remote_url: url,
        remote_ref: rref,
        sha,
        issued_at: now,
        expires_at: now.saturating_add(PUSH_GRANT_TTL_SECS),
        session_id: session,
    };
    match state::write_json_atomic(&path, &file) {
        Determination::Known(()) => {
            format!("fde ask-record: recorded a push grant for {rref} at {sha}")
        }
        Determination::Undetermined(why) => format!(
            "fde ask-record: no push grant written for {rref}: {}",
            why.as_str()
        ),
    }
}

/// Every `state_key` in a `[fde-forget <state_key>]` marker of `question`.
fn forget_markers(question: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(FORGET_MARKER_PREFIX) {
        rest = &rest[i + FORGET_MARKER_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        if is_hex64(&rest[..end]) {
            out.push(rest[..end].to_string());
        }
        rest = &rest[end..];
    }
    out
}

/// A recorded Ask approval of removing one registration.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgetApproval {
    pub schema: u32,
    /// The Claude Code session the answer came from ("" when absent).
    pub session_id: String,
    /// Unix seconds when the hook recorded it.
    pub recorded_at: u64,
    /// SHA-256 of the registration file the approval was given under (see
    /// [`crate::ratify::registration_fingerprint`]); an approval given under
    /// an earlier registration never equals the current one.
    pub registration: String,
}

/// Read the recorded removal approval of `state_key`: `Known(None)` when there
/// is none.
pub fn read_forget(state_dir: &Path, state_key: &str) -> Determination<Option<ForgetApproval>> {
    let path = state::target_dir(state_dir, state_key).join(FORGET_APPROVAL_FILE);
    match std::fs::read(&path) {
        Ok(b) => match serde_json::from_slice::<ForgetApproval>(&b) {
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

/// `(state_key, fingerprint, item)` of one marker.
type Marker = (String, String, String);

/// What an AskUserQuestion payload approves: the session, the spec-item
/// markers (answer `批准する`) and the removal keys (answer `削除する`).
type Approvals = (
    String,
    Vec<Marker>,
    Vec<String>,
    Vec<AcceptAnswer>,
    Vec<PushGrant>,
);

/// One answer to a question carrying `[fde-accept:<state_key>:<fingerprint>]`:
/// `(state_key, fingerprint, answered 同意する)`. Any answer counts (the last
/// one wins), only the exact label accepts.
type AcceptAnswer = (String, String, bool);

fn approvals(payload: &str) -> Result<Approvals, String> {
    let v: Value =
        serde_json::from_str(payload).map_err(|e| format!("unparseable payload: {e}"))?;
    if v.get("tool_name").and_then(Value::as_str) != Some("AskUserQuestion") {
        return Err("tool_name is not AskUserQuestion".into());
    }
    // Without the call itself (`tool_input.questions`) there is nothing whose
    // answers could be checked, so nothing is recorded (ratification and
    // acceptance alike).
    let has_call = v
        .pointer("/tool_input/questions")
        .and_then(Value::as_array)
        .is_some_and(|q| !q.is_empty());
    if !has_call {
        return Err("tool_input is not an AskUserQuestion call (no questions to check)".into());
    }
    // An answer the model wrote into its own tool call is not the human's.
    // Claude Code itself copies the human's answers into `tool_input.answers`
    // before PostToolUse (observed 2026-12-11), so a filled field alone does
    // not tell who wrote it: the model's original call, as the transcript
    // recorded it, must carry no answers, and the answered questions must be
    // ones that call asked. Required in EVERY case (answers present, empty or
    // absent): a payload without a transcript proves nothing.
    // Unverifiable = not recorded.
    let answers = v
        .pointer("/tool_response/answers")
        .and_then(Value::as_object)
        .ok_or("tool_response.answers is absent or not an object")?;
    model_call_proves_answers(&v, answers.keys().map(String::as_str))?;
    let session = v
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut found = Vec::new();
    let mut forgets = Vec::new();
    let mut accepts = Vec::new();
    let mut grants = Vec::new();
    for (question, answer) in answers {
        for (key, fp) in crate::accept::markers(question) {
            accepts.push((key, fp, answer.as_str() == Some(ACCEPT_LABEL)));
        }
        if answer.as_str() == Some(APPROVE_LABEL) {
            found.extend(markers(question));
        }
        if answer.as_str() == Some(PUSH_GRANT_LABEL) {
            grants.extend(push_grant_markers(question));
        }
        if answer.as_str() == Some(FORGET_LABEL) {
            forgets.extend(forget_markers(question));
        }
    }
    Ok((session, found, forgets, accepts, grants))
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
fn model_call_proves_answers<'a>(
    v: &Value,
    answered: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let path = v
        .get("transcript_path")
        .and_then(Value::as_str)
        .ok_or("the payload has no transcript_path to prove the answers with")?;
    let id = v
        .get("tool_use_id")
        .and_then(Value::as_str)
        .ok_or("the payload has no tool_use_id to prove the answers with")?;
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
                && c.get("name").and_then(Value::as_str) == Some("AskUserQuestion")
                && c.get("id").and_then(Value::as_str) == Some(id)
            {
                if !is_empty_answers(c.pointer("/input/answers")) {
                    return Err(
                        "the model's own AskUserQuestion call pre-filled the answers".into(),
                    );
                }
                let asked: Vec<&str> = c
                    .pointer("/input/questions")
                    .and_then(Value::as_array)
                    .map(|qs| {
                        qs.iter()
                            .filter_map(|q| q.get("question").and_then(Value::as_str))
                            .collect()
                    })
                    .unwrap_or_default();
                for q in answered {
                    if !asked.contains(&q) {
                        return Err(format!(
                            "the answered question {q:?} is not one the transcript's tool_use {id} asked"
                        ));
                    }
                }
                return Ok(());
            }
        }
    }
    Err(format!(
        "the transcript {path} has no AskUserQuestion tool_use {id} to prove the answers with"
    ))
}

pub(crate) fn now_secs() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// `fde ask-record`: record the approvals in `payload`. Returns the notes to
/// print on stderr (what was recorded, or why nothing was). Never fails the
/// hook; an unrecorded approval is only ever a missing one.
pub fn record(payload: &str, state_dir: &Path) -> Vec<String> {
    match harness_core::config::account_home() {
        Some(home) => record_at(payload, state_dir, &home, now_secs()),
        None => record_with(payload, state_dir, None, now_secs()),
    }
}

/// [`record`] with the account home and the clock injected (`None` clock:
/// no push grant is written). Never reads the environment.
pub fn record_at(payload: &str, state_dir: &Path, home: &Path, now: Option<u64>) -> Vec<String> {
    record_with(payload, state_dir, Some(home), now)
}

fn record_with(
    payload: &str,
    state_dir: &Path,
    home: Option<&Path>,
    now: Option<u64>,
) -> Vec<String> {
    let (session, found, forgets, accepts, grants) = match approvals(payload) {
        Ok(x) => x,
        Err(why) => return vec![format!("fde ask-record: nothing recorded: {why}")],
    };
    let mut notes = Vec::new();
    notes.extend(crate::owner::record_approvals(payload, state_dir, &session));
    for grant in &grants {
        notes.push(write_push_grant(grant, &session, home, now));
    }
    for key in forgets {
        notes.push(record_forget(state_dir, &key, &session));
    }
    for (key, fp, accepted) in accepts {
        let Some(at) = now_secs() else {
            notes.push("fde ask-record: nothing recorded: the clock is unreadable".into());
            continue;
        };
        notes.push(crate::accept::record(
            state_dir, &key, &fp, accepted, &session, at,
        ));
    }
    for (key, fp, item) in found {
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
        // Keep an earlier approval only when it is for the same spec bytes
        // and was given under the current registration; anything else
        // (another fingerprint, an approval from before `fde begin`, an
        // unreadable registration or approval) starts afresh.
        let Some(registration) = crate::ratify::registration_fingerprint(state_dir, &key) else {
            notes.push(format!(
                "fde ask-record: nothing recorded for {key}: its registration is unreadable"
            ));
            continue;
        };
        let mut a = match read(state_dir, &key) {
            Determination::Known(Some(old))
                if old.fingerprint == fp && old.registration == registration =>
            {
                old
            }
            _ => AskApproval {
                schema: SCHEMA,
                fingerprint: fp,
                session_id: session.clone(),
                recorded_at: at,
                items: Vec::new(),
                registration,
            },
        };
        if !a.items.contains(&item) {
            a.items.push(item.clone());
            a.items.sort();
        }
        let path = state::target_dir(state_dir, &key).join(ASK_APPROVAL_FILE);
        match state::write_json_atomic(&path, &a) {
            Determination::Known(()) => notes.push(format!(
                "fde ask-record: recorded the Ask approval of {item} for {key}"
            )),
            Determination::Undetermined(why) => notes.push(format!(
                "fde ask-record: nothing recorded for {key} {item}: {}",
                why.as_str()
            )),
        }
    }
    notes
}

/// Record the removal approval of `key` (registered keys only), bound to the
/// current registration. Returns the note to print.
fn record_forget(state_dir: &Path, key: &str, session: &str) -> String {
    if !crate::ratify::is_registered_key(state_dir, key) {
        return format!(
            "fde ask-record: nothing recorded for {key}: no registered target has this state key"
        );
    }
    let Some(at) = now_secs() else {
        return "fde ask-record: nothing recorded: the clock is unreadable".into();
    };
    let Some(registration) = crate::ratify::registration_fingerprint(state_dir, key) else {
        return format!(
            "fde ask-record: nothing recorded for {key}: its registration is unreadable"
        );
    };
    let a = ForgetApproval {
        schema: SCHEMA,
        session_id: session.to_string(),
        recorded_at: at,
        registration,
    };
    let path = state::target_dir(state_dir, key).join(FORGET_APPROVAL_FILE);
    match state::write_json_atomic(&path, &a) {
        Determination::Known(()) => {
            format!("fde ask-record: recorded the Ask approval of removing {key}")
        }
        Determination::Undetermined(why) => {
            format!(
                "fde ask-record: nothing recorded for {key}: {}",
                why.as_str()
            )
        }
    }
}

/// Read the recorded approval of `state_key`: `Known(None)` when there is none.
pub fn read(state_dir: &Path, state_key: &str) -> Determination<Option<AskApproval>> {
    let path = state::target_dir(state_dir, state_key).join(ASK_APPROVAL_FILE);
    match std::fs::read(&path) {
        Ok(b) => match serde_json::from_slice::<AskApproval>(&b) {
            Ok(a) if a.schema == SCHEMA => Determination::Known(Some(a)),
            Ok(a) if a.schema == LEGACY_SCHEMA => Determination::Known(None),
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

#[cfg(test)]
#[path = "ask/push_grant_tests.rs"]
mod push_grant_tests;
