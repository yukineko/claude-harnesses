//! The final confirmation of a delegated target (ruling S6,
//! docs/DESIGN-fde-autonomous-run.md 「裁定 S6」).
//!
//! A delegated ratification lets the AI run begin to GREEN without asking, but
//! the human still agrees once, at the end. The agent asks with an
//! AskUserQuestion whose text carries `[fde-accept:<state_key>:<spec sha256>]`
//! and whose accepting option is exactly [`crate::ask::ACCEPT_LABEL`]. The
//! `fde ask-record` hook ([`crate::ask::record`], which applies the same
//! proofs as for the ratification approval: AskUserQuestion only, no answers
//! the model pre-filled, a registered key) hands every answer to [`record`],
//! and `fde report` reads it back with [`confirmation`].
//!
//! * The LAST answer wins: an answer other than `同意する` replaces an earlier
//!   acceptance, so the line returns to `最終確認: 待ち`.
//! * The answer is bound to the ratification epoch and the evidence ledger's
//!   content (SHA-256 of the registration, `ratification.json` and the ledger),
//!   never to a time: a new `fde begin`, re-ratification or evidence record
//!   makes it stale and a new answer is needed.
//! * Anything unreadable is `待ち` with the reason, never `済`.
//!
//! Nothing here blocks a merge, push or delivery: withholding them until `済`
//! is the SKILL's instruction to the agent, not a fde mechanism.

use std::path::Path;

use harness_core::verdict::Determination;
use serde_json::Value;

use crate::ask::{is_hex64, ACCEPT_FILE};
use crate::state;

const MARKER_PREFIX: &str = "[fde-accept:";
const SCHEMA: u32 = 1;

/// Every `(state_key, fingerprint)` of a `[fde-accept:<state_key>:<fp>]`
/// marker in `question` (both 64 lowercase hex; anything else is no marker).
pub(crate) fn markers(question: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = question;
    while let Some(i) = rest.find(MARKER_PREFIX) {
        rest = &rest[i + MARKER_PREFIX.len()..];
        let Some(end) = rest.find(']') else { break };
        let words: Vec<&str> = rest[..end].split(':').collect();
        if let [key, fp] = words.as_slice() {
            if is_hex64(key) && is_hex64(fp) {
                out.push(((*key).to_string(), (*fp).to_string()));
            }
        }
        rest = &rest[end..];
    }
    out
}

/// The last answer to the final confirmation question of one target.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    schema: u32,
    /// Whether the answer was exactly `同意する`.
    accepted: bool,
    /// Spec fingerprint named by the question's marker.
    fingerprint: String,
    /// The Claude Code session the answer came from ("" when absent).
    session_id: String,
    /// Unix seconds when the hook recorded it (informational; never compared).
    recorded_at: u64,
    /// SHA-256 of the registration file at answer time.
    registration: String,
    /// SHA-256 of `ratification.json` at answer time.
    ratification: String,
    /// SHA-256 of the evidence ledger at answer time.
    ledger: String,
}

/// `(registration, ratification, ledger)` digests of `state_key` now.
fn epoch_digests(state_dir: &Path, key: &str) -> Result<(String, String, String), String> {
    let dir = state::target_dir(state_dir, key);
    let registration = crate::ratify::registration_fingerprint(state_dir, key)
        .ok_or("the registration is unreadable")?;
    let read = |name: &str| {
        std::fs::read(dir.join(name))
            .map(|b| crate::ratify::fingerprint(&b))
            .map_err(|e| format!("cannot read {name}: {e}"))
    };
    Ok((
        registration,
        read(crate::ratify::RATIFICATION_FILE)?,
        read(crate::evidence::LEDGER_FILE)?,
    ))
}

/// The spec fingerprint recorded in `ratification.json`, when readable.
fn ratified_fingerprint(state_dir: &Path, key: &str) -> Option<String> {
    let path = state::target_dir(state_dir, key).join(crate::ratify::RATIFICATION_FILE);
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.get("fingerprint")?.as_str().map(str::to_owned)
}

/// Record one answer to the final confirmation question (registered keys
/// whose marker names the ratified spec only). Returns the note to print.
pub(crate) fn record(
    state_dir: &Path,
    key: &str,
    fp: &str,
    accepted: bool,
    session: &str,
    at: u64,
) -> String {
    if !crate::ratify::is_registered_key(state_dir, key) {
        return format!(
            "fde ask-record: nothing recorded for {key}: no registered target has this state key"
        );
    }
    if ratified_fingerprint(state_dir, key).as_deref() != Some(fp) {
        return format!(
            "fde ask-record: nothing recorded for {key}: the marker's spec {fp} is not the \
             ratified spec"
        );
    }
    let (registration, ratification, ledger) = match (epoch_digests(state_dir, key), accepted) {
        (Ok(d), _) => d,
        // A declining answer is recorded even when the digests cannot be
        // read: it can only move the line back to 待ち, and it must replace
        // an earlier acceptance.
        (Err(_), false) => (String::new(), String::new(), String::new()),
        (Err(why), true) => {
            return format!("fde ask-record: nothing recorded for {key}: {why}");
        }
    };
    let a = Answer {
        schema: SCHEMA,
        accepted,
        fingerprint: fp.to_string(),
        session_id: session.to_string(),
        recorded_at: at,
        registration,
        ratification,
        ledger,
    };
    let path = state::target_dir(state_dir, key).join(ACCEPT_FILE);
    match state::write_json_atomic(&path, &a) {
        Determination::Known(()) => format!(
            "fde ask-record: recorded the final-confirmation answer for {key} ({})",
            if accepted { "accepted" } else { "not accepted" }
        ),
        Determination::Undetermined(why) => {
            format!(
                "fde ask-record: nothing recorded for {key}: {}",
                why.as_str()
            )
        }
    }
}

/// State of the final confirmation of a finished, delegated target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmation {
    /// A human answered `同意する` for this spec, epoch and evidence.
    Done,
    /// Waiting; the string says why (never a silent default).
    Pending(String),
}

/// The final confirmation of `state_key` for the ratified spec `spec_fp`.
/// Every failure to read is `Pending` with the reason.
pub fn confirmation(state_dir: &Path, state_key: &str, spec_fp: &str) -> Confirmation {
    let path = state::target_dir(state_dir, state_key).join(ACCEPT_FILE);
    let rec: Answer = match state::read_json(&path) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Confirmation::Pending("no answer yet".into()),
        Determination::Undetermined(why) => {
            return Confirmation::Pending(format!("the record is unreadable: {}", why.as_str()))
        }
    };
    if rec.schema != SCHEMA {
        return Confirmation::Pending(format!("the record has unknown schema {}", rec.schema));
    }
    if !rec.accepted {
        return Confirmation::Pending("the last answer was not 同意する".into());
    }
    if rec.fingerprint != spec_fp {
        return Confirmation::Pending("the answer was for a different spec".into());
    }
    match epoch_digests(state_dir, state_key) {
        Ok(now) if now == (rec.registration, rec.ratification, rec.ledger) => Confirmation::Done,
        Ok(_) => Confirmation::Pending(
            "the answer predates the current ratification or evidence ledger".into(),
        ),
        Err(why) => Confirmation::Pending(format!("cannot compare the answer: {why}")),
    }
}
