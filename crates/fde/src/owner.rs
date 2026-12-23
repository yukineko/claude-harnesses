//! Owner store (R4, fde-multisession).
//!
//! `<state_dir>/targets/<key>/owner.json` = `{schema: 1, owner,
//! registered_session, handover_from?}`. It is a file of its own so that
//! `registration.json` keeps the pre-change shape (an old gate parses it with
//! `deny_unknown_fields`); old binaries ignore `owner.json`.
//!
//! * `fde begin` writes owner.json BEFORE registration.json and refuses without
//!   a determinable session id (`CLAUDE_CODE_SESSION_ID`, trimmed, non-blank).
//! * `fde deliver` / `fde forget` of a target with a valid owner.json are
//!   restricted to the owner or the session-master of the repo group (read-only
//!   from `<SESSION_MASTER_HOME>/groups/<sha256(git common dir)[..16]>/state.json`
//!   field `master`).
//! * owner.json ABSENT (ENOENT under a readable state dir) = legacy
//!   registration = unowned: any same-project session may deliver or forget
//!   it, as before. Present but not a regular file (directory, symlink, ...)
//!   or any other stat error = corrupt: every owner-gated action is refused.
//! * owner.json present as a file but unreadable, unparsable or with a blank
//!   owner is corrupt: the owner is undeterminable and every owner-gated action
//!   is refused.
//! * `fde run handover --to S` rewrites only owner.json. `--by-ask` consumes a
//!   recorded human approval of `[fde-handover <state_key> <session>]` with the
//!   option `引き継ぐ` (the same store pattern as `[fde-forget <key>]`).
//! * `fde forget` removes owner.json LAST (see `ratify::forget`).

use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::state;
use crate::target::ResolvedTarget;

pub const OWNER_FILE: &str = "owner.json";
pub const HANDOVER_APPROVAL_FILE: &str = "handover-approval.json";
pub const HANDOVER_LABEL: &str = "引き継ぐ";
const HANDOVER_PREFIX: &str = "[fde-handover ";
const SCHEMA: u32 = 1;
const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnerRecord {
    pub schema: u32,
    pub owner: String,
    pub registered_session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handover_from: Option<String>,
}

/// What owner.json says about a target.
#[derive(Debug)]
pub enum Owner {
    /// owner.json is absent (state dir readable): a legacy registration, unowned.
    Unowned,
    Owned(OwnerRecord),
    /// owner.json exists but cannot be trusted; the reason.
    Corrupt(String),
}

/// The calling session: `CLAUDE_CODE_SESSION_ID`, `None` when absent or blank.
pub fn session_id() -> Option<String> {
    let v = std::env::var(SESSION_VAR).ok()?;
    let t = v.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn owner_path(state_dir: &Path, key: &str) -> PathBuf {
    state::target_dir(state_dir, key).join(OWNER_FILE)
}

pub fn read(state_dir: &Path, key: &str) -> Owner {
    let path = owner_path(state_dir, key);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Absent is legacy only if the state dir itself is readable.
            let dir = state::target_dir(state_dir, key);
            return match std::fs::read_dir(&dir) {
                Ok(_) => Owner::Unowned,
                Err(e2) => Owner::Corrupt(format!("cannot read {}: {e2}", dir.display())),
            };
        }
        Err(e) => return Owner::Corrupt(format!("cannot stat {}: {e}", path.display())),
        // Present but not a regular file (directory, symlink, ...): the owner
        // cannot be determined, so Corrupt (owner-gated actions refuse),
        // never the legacy Unowned.
        Ok(m) if !m.is_file() => {
            return Owner::Corrupt(format!("{} is not a regular file", path.display()))
        }
        Ok(_) => {}
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => return Owner::Corrupt(format!("cannot read {}: {e}", path.display())),
    };
    match serde_json::from_slice::<OwnerRecord>(&bytes) {
        Ok(r) if r.schema == SCHEMA && !r.owner.trim().is_empty() => Owner::Owned(r),
        // fde-t16 R5: a blank owner and a different schema are separate causes;
        // only a LARGER schema gets the "this fde is older" hint.
        Ok(r) if r.schema != SCHEMA => Owner::Corrupt(format!(
            "{} has an unknown schema {}{}",
            path.display(),
            r.schema,
            crate::schema_hint::newer_schema_hint(u64::from(r.schema), SCHEMA)
        )),
        Ok(_) => Owner::Corrupt(format!("{} has a blank owner", path.display())),
        Err(e) => Owner::Corrupt(format!("{} is not valid owner JSON: {e}", path.display())),
    }
}

pub fn write(state_dir: &Path, key: &str, rec: &OwnerRecord) -> Determination<()> {
    state::write_json_atomic(&owner_path(state_dir, key), rec)
}

/// Write the owner record of a fresh registration.
pub fn write_registrant(state_dir: &Path, key: &str, session: &str) -> Determination<()> {
    write(
        state_dir,
        key,
        &OwnerRecord {
            schema: SCHEMA,
            owner: session.to_string(),
            registered_session: session.to_string(),
            handover_from: None,
        },
    )
}

/// The session-master of the repo group of `root`, read-only; `None` when it
/// cannot be determined (then only the owner passes): `Err(reason)`.
pub(crate) fn master_of(root: &Path) -> Result<String, String> {
    let common = match crate::git::common_dir(root) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return Err(format!("git common dir: {why}")),
    };
    let home = match std::env::var_os("SESSION_MASTER_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => match std::env::var_os("HOME") {
            Some(h) if !h.is_empty() => PathBuf::from(h).join(".session-master"),
            _ => return Err("neither SESSION_MASTER_HOME nor HOME is set".to_string()),
        },
    };
    let digest = Sha256::digest(common.to_string_lossy().as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let path = home.join("groups").join(&hex[..16]).join("state.json");
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;
    match v.get("master").and_then(Value::as_str).map(str::trim) {
        Some(m) if !m.is_empty() => Ok(m.to_string()),
        _ => Err(format!("{} names no master", path.display())),
    }
}

/// `Ok` when the calling session may perform the owner-gated `action`
/// (`deliver`, `forget`, `handover`) on the target; else the refusal text.
pub fn authorize(state_dir: &Path, key: &str, root: &Path, action: &str) -> Result<(), String> {
    match read(state_dir, key) {
        Owner::Unowned => Ok(()),
        Owner::Corrupt(why) => Err(format!(
            "refused: the owner of {} cannot be determined ({why}); `fde {action}` is refused \
             (a human may use `fde forget --by-ask` / `fde run handover --by-ask`)",
            root.display()
        )),
        Owner::Owned(rec) => {
            let Some(me) = session_id() else {
                return Err(format!(
                    "refused: `fde {action}` of {} needs a session id ({SESSION_VAR} is absent or \
                     blank); the target is owned by {}",
                    root.display(),
                    rec.owner
                ));
            };
            if me == rec.owner || matches!(master_of(root), Ok(m) if m == me) {
                Ok(())
            } else {
                Err(format!(
                    "refused: `fde {action}` of {} is for its owner ({}) or the session-master; \
                     this session is {me}",
                    root.display(),
                    rec.owner
                ))
            }
        }
    }
}

/// One line for `fde report`.
pub fn report_line(state_dir: &Path, key: &str) -> String {
    match read(state_dir, key) {
        Owner::Unowned => "owner: unowned (legacy registration)".to_string(),
        Owner::Owned(r) => format!("owner: {}", r.owner),
        Owner::Corrupt(why) => format!("owner: undeterminable ({why})"),
    }
}

/// `fde run handover --to <to> [--by-ask]`.
pub fn handover(t: &ResolvedTarget, state_dir: &Path, to: &str, by_ask: bool) -> Verdict {
    let to = to.trim();
    if to.is_empty() {
        return Verdict::violation("refused: --to needs a non-blank session id");
    }
    if !crate::ratify::is_registered_key(state_dir, &t.state_key) {
        return Verdict::violation(format!(
            "refused: target {} is not registered",
            t.root.display()
        ));
    }
    let current = read(state_dir, &t.state_key);
    let me = session_id();
    if by_ask {
        match consume_approval(state_dir, &t.state_key, to) {
            Ok(()) => {}
            Err(v) => return v,
        }
    } else {
        if me.is_none() {
            return Verdict::violation(format!(
                "refused: `fde run handover` needs a session id ({SESSION_VAR} is absent or blank)"
            ));
        }
        if let Err(why) = authorize(state_dir, &t.state_key, &t.root, "run handover") {
            return Verdict::violation(why);
        }
    }
    let registered_session = match &current {
        Owner::Owned(r) => r.registered_session.clone(),
        Owner::Unowned => me.clone().unwrap_or_default(),
        // Reached only through --by-ask: the corrupt record is replaced.
        Owner::Corrupt(_) => me.clone().unwrap_or_default(),
    };
    let handover_from = match &current {
        Owner::Owned(r) => Some(r.owner.clone()),
        _ => None,
    };
    let rec = OwnerRecord {
        schema: SCHEMA,
        owner: to.to_string(),
        registered_session,
        handover_from,
    };
    match write(state_dir, &t.state_key, &rec) {
        Determination::Known(()) => {}
        Determination::Undetermined(why) => return why.into_verdict(),
    }
    if by_ask {
        // Best effort: a leftover approval only names this same `to` and the
        // same registration, and is removed with the target on forget.
        let _ = std::fs::remove_file(
            state::target_dir(state_dir, &t.state_key).join(HANDOVER_APPROVAL_FILE),
        );
    }
    Verdict::from_findings(Vec::new())
}

// ---------------------------------------------------------------- approvals

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HandoverApproval {
    schema: u32,
    session_id: String,
    recorded_at: u64,
    to: String,
    registration: String,
}

/// `(state_key, session)` of every `[fde-handover <key> <session>]` marker.
pub(crate) fn markers(question: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(HANDOVER_PREFIX) {
        rest = &rest[i + HANDOVER_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        let mut it = rest[..end].split_whitespace();
        if let (Some(k), Some(s), None) = (it.next(), it.next(), it.next()) {
            if crate::ask::is_hex64(k) {
                out.push((k.to_string(), s.to_string()));
            }
        }
        rest = &rest[end..];
    }
    out
}

/// Called by `ask::record` after the transcript proved the answers: records one
/// approval per `[fde-handover ..]` question answered `引き継ぐ`.
pub fn record_approvals(payload: &str, state_dir: &Path, session: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(payload) else {
        return Vec::new();
    };
    let Some(answers) = v
        .pointer("/tool_response/answers")
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    for (question, answer) in answers {
        if answer.as_str() != Some(HANDOVER_LABEL) {
            continue;
        }
        for (key, to) in markers(question) {
            notes.push(record_one(state_dir, &key, &to, session).unwrap_or_else(|e| e));
        }
    }
    notes
}

/// `Ok(note)` when the approval was written, `Err(note)` when nothing was.
pub(crate) fn record_one(
    state_dir: &Path,
    key: &str,
    to: &str,
    session: &str,
) -> Result<String, String> {
    let Some(at) = crate::ask::now_secs() else {
        return Err("fde ask-record: nothing recorded: the clock is unreadable".into());
    };
    let Some(registration) = crate::ratify::registration_fingerprint(state_dir, key) else {
        return Err(format!(
            "fde ask-record: nothing recorded for {key}: its registration is unreadable"
        ));
    };
    let a = HandoverApproval {
        schema: SCHEMA,
        session_id: session.to_string(),
        recorded_at: at,
        to: to.to_string(),
        registration,
    };
    let path = state::target_dir(state_dir, key).join(HANDOVER_APPROVAL_FILE);
    match state::write_json_atomic(&path, &a) {
        Determination::Known(()) => Ok(format!(
            "fde ask-record: recorded the Ask approval of handing {key} over to {to}"
        )),
        Determination::Undetermined(why) => Err(format!(
            "fde ask-record: nothing recorded for {key}: {}",
            why.as_str()
        )),
    }
}

fn consume_approval(state_dir: &Path, key: &str, to: &str) -> Result<(), Verdict> {
    let path = state::target_dir(state_dir, key).join(HANDOVER_APPROVAL_FILE);
    let a = match state::read_json::<HandoverApproval>(&path) {
        Determination::Known(Some(a)) => a,
        Determination::Known(None) => {
            return Err(Verdict::violation(format!(
                "refused: no handover approval is recorded: ask the human with AskUserQuestion \
                 (question carrying `[fde-handover {key} {to}]`, option `{HANDOVER_LABEL}`) first"
            )))
        }
        Determination::Undetermined(why) => return Err(why.into_verdict()),
    };
    let Some(reg) = crate::ratify::registration_fingerprint(state_dir, key) else {
        return Err(Verdict::undetermined(
            "refused: the registration cannot be read to check the handover approval",
        ));
    };
    if a.schema != SCHEMA || a.to != to || a.registration != reg {
        return Err(Verdict::violation(format!(
            "refused: the recorded handover approval is not for handing {key} over to {to} \
             under the current registration"
        )));
    }
    Ok(())
}
