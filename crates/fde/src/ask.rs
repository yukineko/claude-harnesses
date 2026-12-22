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
pub(crate) fn markers(question: &str) -> Vec<Marker> {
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
pub(crate) type PushGrant = (String, String, String);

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
pub(crate) fn push_grant_markers(question: &str) -> Vec<PushGrant> {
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
/// `Ok(note)` when the file was written, `Err(note)` when nothing was.
pub(crate) fn write_push_grant(
    grant: &PushGrant,
    session: &str,
    home: Option<&Path>,
    now: Option<u64>,
) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let (url, rref, sha) = grant;
    let Some(now) = now else {
        return Err("fde ask-record: no push grant written: the clock is unreadable".into());
    };
    let Some(home) = home else {
        return Err(
            "fde ask-record: no push grant written: the account home is undeterminable".into(),
        );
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
        Determination::Known(()) => Ok(format!(
            "fde ask-record: recorded a push grant for {rref} at {sha}"
        )),
        Determination::Undetermined(why) => Err(format!(
            "fde ask-record: no push grant written for {rref}: {}",
            why.as_str()
        )),
    }
}

/// Every `state_key` in a `[fde-forget <state_key>]` marker of `question`.
pub(crate) fn forget_markers(question: &str) -> Vec<String> {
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
                "{}: unknown schema {}{}",
                path.display(),
                a.schema,
                crate::schema_hint::newer_schema_hint(u64::from(a.schema), SCHEMA)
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
type Approvals = (String, Vec<Marker>, Vec<String>, Vec<PushGrant>);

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
    let mut grants = Vec::new();
    for (question, answer) in answers {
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
    Ok((session, found, forgets, grants))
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

const MUX_ASK_PREFIX: &str = "[mux-ask ";

/// Every well-formed `[mux-ask <id> <fp>]` marker of `question` (`fp` = 12 lowercase hex);
/// malformed ones are skipped.
fn mux_ask_markers(question: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(MUX_ASK_PREFIX) {
        rest = &rest[i + MUX_ASK_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        let words: Vec<&str> = rest[..end].split(' ').collect();
        if let [id, fp] = words.as_slice() {
            let id_ok = !id.is_empty()
                && !id.starts_with('.')
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            let fp_ok = fp.len() == 12 && fp.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
            if id_ok && fp_ok {
                out.push(((*id).to_string(), (*fp).to_string()));
            }
        }
        rest = &rest[end..];
    }
    out
}

/// First 12 lowercase hex chars of the SHA-256 of `question`.
fn mux_fingerprint(question: &str) -> String {
    use sha2::{Digest, Sha256};
    let h: String = Sha256::digest(question.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    h[..12].to_string()
}

/// The one `<home>/.backlog/asks/<slug>/<id>.json` for `id`; any other count or IO error is `Err`.
fn find_mux_ask(asks_root: &Path, id: &str) -> Result<std::path::PathBuf, String> {
    let slugs = std::fs::read_dir(asks_root)
        .map_err(|e| format!("cannot read the ask store {}: {e}", asks_root.display()))?;
    let mut found = Vec::new();
    for slug in slugs {
        let slug = slug
            .map_err(|e| format!("cannot read an entry of {}: {e}", asks_root.display()))?
            .path();
        let cand = slug.join(format!("{id}.json"));
        if cand.is_file() {
            found.push(cand);
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("no ask record {id}")),
        n => Err(format!("{n} ask records are named {id}")),
    }
}

/// Record the human's answer to each `[mux-ask <id> <fp>]` question (docs/specs/fde-multiplex.md
/// §4.3). The caller has already required the transcript proof ([`approvals`]). The record becomes
/// `answered` only when the fingerprint matches the stored question, the record is `open`, and the
/// answer equals one option label of that question exactly; anything else writes nothing.
fn record_mux_asks(payload: &str, home: &Path) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(payload) else {
        return Vec::new();
    };
    let Some(answers) = v
        .pointer("/tool_response/answers")
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let asked = v
        .pointer("/tool_input/questions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let asks_root = home.join(".backlog").join("asks");
    let mut notes = Vec::new();
    for (question, answer) in answers {
        for (id, fp) in mux_ask_markers(question) {
            notes.push(record_one_mux_ask(
                &asks_root, &asked, question, answer, &id, &fp,
            ));
        }
    }
    notes
}

fn record_one_mux_ask(
    asks_root: &Path,
    asked: &[Value],
    question: &str,
    answer: &Value,
    id: &str,
    fp: &str,
) -> String {
    let nothing = |why: String| format!("fde ask-record: nothing recorded for mux-ask {id}: {why}");
    let path = match find_mux_ask(asks_root, id) {
        Ok(p) => p,
        Err(why) => return nothing(why),
    };
    let mut rec: Value = match std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(r) => r,
        Err(e) => return nothing(format!("cannot read {}: {e}", path.display())),
    };
    let Some(stored_q) = rec.get("question").and_then(Value::as_str) else {
        return nothing("the record has no question".into());
    };
    if mux_fingerprint(stored_q) != fp {
        return nothing("the fingerprint does not match the stored question".into());
    }
    if rec.get("status").and_then(Value::as_str) != Some("open") {
        return nothing("the ask is not open".into());
    }
    let Some(label) = answer.as_str() else {
        return nothing("the answer is not a string".into());
    };
    let is_label = asked
        .iter()
        .filter(|q| q.get("question").and_then(Value::as_str) == Some(question))
        .filter_map(|q| q.get("options").and_then(Value::as_array))
        .flatten()
        .any(|o| o.get("label").and_then(Value::as_str) == Some(label));
    if !is_label {
        return nothing("the answer is not exactly one of the question's option labels".into());
    }
    let Some(obj) = rec.as_object_mut() else {
        return nothing("the record is not a JSON object".into());
    };
    obj.insert("status".into(), Value::String("answered".into()));
    obj.insert("answer".into(), Value::String(label.to_string()));
    match state::write_json_atomic(&path, &rec) {
        Determination::Known(()) => {
            format!("fde ask-record: recorded the mux-ask answer for {id}")
        }
        Determination::Undetermined(why) => nothing(why.as_str().to_string()),
    }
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
    let (session, found, forgets, grants) = match approvals(payload) {
        Ok(x) => x,
        Err(why) => return vec![format!("fde ask-record: nothing recorded: {why}")],
    };
    let mut notes = Vec::new();
    notes.extend(crate::owner::record_approvals(payload, state_dir, &session));
    if let Some(home) = home {
        notes.extend(record_mux_asks(payload, home));
    }
    for grant in &grants {
        notes.push(write_push_grant(grant, &session, home, now).unwrap_or_else(|e| e));
    }
    for key in forgets {
        notes.push(record_forget(state_dir, &key, &session).unwrap_or_else(|e| e));
    }
    for (key, fp, item) in found {
        notes.push(record_item(state_dir, &key, fp, item, &session).unwrap_or_else(|e| e));
    }
    notes
}

/// Record the approval of one spec item (`[fde-ratify <key> <fp> <item>]`
/// answered `批准する`): the one writer of `ask-approval.json`, shared by the
/// interactive hook and `fde remote-apply`. `Ok(note)` when written,
/// `Err(note)` when nothing was.
pub(crate) fn record_item(
    state_dir: &Path,
    key: &str,
    fp: String,
    item: String,
    session: &str,
) -> Result<String, String> {
    {
        if !crate::ratify::is_registered_key(state_dir, key) {
            return Err(format!(
                "fde ask-record: nothing recorded for {key}: no registered target has this state key"
            ));
        }
        let Some(at) = now_secs() else {
            return Err("fde ask-record: nothing recorded: the clock is unreadable".into());
        };
        // Keep an earlier approval only when it is for the same spec bytes
        // and was given under the current registration; anything else
        // (another fingerprint, an approval from before `fde begin`, an
        // unreadable registration or approval) starts afresh.
        let Some(registration) = crate::ratify::registration_fingerprint(state_dir, key) else {
            return Err(format!(
                "fde ask-record: nothing recorded for {key}: its registration is unreadable"
            ));
        };
        let mut a = match read(state_dir, key) {
            Determination::Known(Some(old))
                if old.fingerprint == fp && old.registration == registration =>
            {
                old
            }
            _ => AskApproval {
                schema: SCHEMA,
                fingerprint: fp,
                session_id: session.to_string(),
                recorded_at: at,
                items: Vec::new(),
                registration,
            },
        };
        if !a.items.contains(&item) {
            a.items.push(item.clone());
            a.items.sort();
        }
        let path = state::target_dir(state_dir, key).join(ASK_APPROVAL_FILE);
        match state::write_json_atomic(&path, &a) {
            Determination::Known(()) => Ok(format!(
                "fde ask-record: recorded the Ask approval of {item} for {key}"
            )),
            Determination::Undetermined(why) => Err(format!(
                "fde ask-record: nothing recorded for {key} {item}: {}",
                why.as_str()
            )),
        }
    }
}

/// Record the removal approval of `key` (registered keys only), bound to the
/// current registration. Returns the note to print.
pub(crate) fn record_forget(state_dir: &Path, key: &str, session: &str) -> Result<String, String> {
    if !crate::ratify::is_registered_key(state_dir, key) {
        return Err(format!(
            "fde ask-record: nothing recorded for {key}: no registered target has this state key"
        ));
    }
    let Some(at) = now_secs() else {
        return Err("fde ask-record: nothing recorded: the clock is unreadable".into());
    };
    let Some(registration) = crate::ratify::registration_fingerprint(state_dir, key) else {
        return Err(format!(
            "fde ask-record: nothing recorded for {key}: its registration is unreadable"
        ));
    };
    let a = ForgetApproval {
        schema: SCHEMA,
        session_id: session.to_string(),
        recorded_at: at,
        registration,
    };
    let path = state::target_dir(state_dir, key).join(FORGET_APPROVAL_FILE);
    match state::write_json_atomic(&path, &a) {
        Determination::Known(()) => Ok(format!(
            "fde ask-record: recorded the Ask approval of removing {key}"
        )),
        Determination::Undetermined(why) => Err(format!(
            "fde ask-record: nothing recorded for {key}: {}",
            why.as_str()
        )),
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
                "{}: unknown schema {}{}",
                path.display(),
                a.schema,
                crate::schema_hint::newer_schema_hint(u64::from(a.schema), SCHEMA)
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

#[cfg(test)]
#[path = "ask/mux_ask_tests.rs"]
mod mux_ask_tests;
