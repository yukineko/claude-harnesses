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
//! * The answer is bound to the ratification epoch, the evidence ledger's
//!   content and the CODE (SHA-256 of the registration, `ratification.json`,
//!   the ledger, and HEAD plus the content of everything not committed and
//!   not ignored: staged, unstaged, untracked), never to a time: a new `fde
//!   begin`, re-ratification, evidence record, commit or file edit makes it
//!   stale and a new answer is needed. The digest is taken in one place
//!   (`code_digest`) for the answer and for the report, with git's exit status
//!   checked and `--no-optional-locks` (the target's index is not touched).
//! * Anything unreadable is `待ち` with the reason, never `済`.
//!
//! Nothing here blocks a merge or push: withholding them until `済` is the
//! SKILL's instruction to the agent, not a fde mechanism. `fde deliver` is the
//! exception: it reads [`judge`] and writes no client document before `済`.

use std::path::Path;

use harness_core::verdict::Determination;
use serde_json::Value;

use crate::ask::{is_hex64, ACCEPT_FILE};
use crate::state;

const MARKER_PREFIX: &str = "[fde-accept:";
const SCHEMA: u32 = 2;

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
    /// Digest of the code at answer time (see [`code_digest`]).
    code: String,
}

/// The digests an answer is bound to: registration, ratification record,
/// evidence ledger and the code.
type Digests = (String, String, String, String);

/// Digest of the code of the registered target: HEAD, the staged diff against
/// HEAD (which names the staged blobs), and the status entries (staged,
/// unstaged, untracked and not ignored) with the current bytes of each named
/// path. This is the ONE place the digest is taken, at answer time and at
/// report time. git runs with `--no-optional-locks` and its exit status is
/// checked ([`crate::git::code_state`]); anything undetermined is an `Err`,
/// which is `待ち`. Limit: a nested repository or submodule is hashed as a
/// directory marker, not by its contents.
fn code_digest(root: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let head = match crate::git::head(root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return Err(format!("git HEAD: {}", why.as_str())),
    };
    let top = match crate::git::show_toplevel(root) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return Err(format!("git toplevel: {}", why.as_str())),
    };
    let (status, cached) = match crate::git::code_state(root) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Err(format!("git state: {}", why.as_str())),
    };
    let mut h = Sha256::new();
    let mut put = |tag: &str, bytes: &[u8]| {
        h.update(tag.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    put("head", head.as_bytes());
    put("cached", cached.as_bytes());
    put("status", status.as_bytes());
    for entry in status.split('\0').filter(|e| !e.is_empty()) {
        let Some(path) = entry.get(3..) else {
            return Err(format!("unreadable git status entry {entry:?}"));
        };
        let full = top.join(path);
        let content: Vec<u8> = match std::fs::symlink_metadata(&full) {
            Ok(m) if m.file_type().is_symlink() => match std::fs::read_link(&full) {
                Ok(t) => [b"link:".as_slice(), t.as_os_str().as_encoded_bytes()].concat(),
                Err(e) => return Err(format!("cannot read link {path}: {e}")),
            },
            Ok(m) if m.is_dir() => b"dir".to_vec(),
            Ok(_) => std::fs::read(&full).map_err(|e| format!("cannot read {path}: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => b"absent".to_vec(),
            Err(e) => return Err(format!("cannot stat {path}: {e}")),
        };
        put(path, &content);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// `(registration, ratification, ledger, code)` digests of `state_key` now.
fn epoch_digests(state_dir: &Path, key: &str) -> Result<Digests, String> {
    let dir = state::target_dir(state_dir, key);
    let registration = crate::ratify::registration_fingerprint(state_dir, key)
        .ok_or("the registration is unreadable")?;
    let root = match crate::ratify::registered_root(state_dir, key) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Err("the target is not registered".into()),
        Determination::Undetermined(why) => return Err(why.as_str().to_string()),
    };
    let read = |name: &str| {
        std::fs::read(dir.join(name))
            .map(|b| crate::ratify::fingerprint(&b))
            .map_err(|e| format!("cannot read {name}: {e}"))
    };
    Ok((
        registration,
        read(crate::ratify::RATIFICATION_FILE)?,
        read(crate::evidence::LEDGER_FILE)?,
        code_digest(&root)?,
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
    let (registration, ratification, ledger, code) = match (epoch_digests(state_dir, key), accepted)
    {
        (Ok(d), _) => d,
        // A declining answer is recorded even when the digests cannot be
        // read: it can only move the line back to 待ち, and it must replace
        // an earlier acceptance.
        (Err(_), false) => (String::new(), String::new(), String::new(), String::new()),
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
        code,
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
    match judge(state_dir, state_key, spec_fp) {
        Judged::Known(c) => c,
        Judged::Unreadable(why) => Confirmation::Pending(why),
    }
}

/// [`confirmation`] with the unreadable cases kept apart: a record or a
/// comparison that cannot be read is not "waiting for the human" but
/// undetermined. `fde report` shows it as pending (its wording is unchanged);
/// `fde deliver` refuses it with exit 2.
pub(crate) enum Judged {
    Known(Confirmation),
    /// The text `fde report` shows after `最終確認: 待ち`.
    Unreadable(String),
}

pub(crate) fn judge(state_dir: &Path, state_key: &str, spec_fp: &str) -> Judged {
    use Confirmation::Pending;
    let path = state::target_dir(state_dir, state_key).join(ACCEPT_FILE);
    let rec: Answer = match state::read_json(&path) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Judged::Known(Pending("no answer yet".into())),
        Determination::Undetermined(why) => {
            return Judged::Unreadable(format!("the record is unreadable: {}", why.as_str()))
        }
    };
    if rec.schema != SCHEMA {
        return Judged::Unreadable(format!("the record has unknown schema {}", rec.schema));
    }
    if !rec.accepted {
        return Judged::Known(Pending("the last answer was not 同意する".into()));
    }
    if rec.fingerprint != spec_fp {
        return Judged::Known(Pending("the answer was for a different spec".into()));
    }
    match epoch_digests(state_dir, state_key) {
        Ok(now) if now == (rec.registration, rec.ratification, rec.ledger, rec.code) => {
            Judged::Known(Confirmation::Done)
        }
        Ok(_) => Judged::Known(Pending(
            "the ratification, the evidence ledger or the code (HEAD, uncommitted or untracked \
             files) changed since the answer"
                .into(),
        )),
        Err(why) => Judged::Unreadable(format!("cannot compare the answer: {why}")),
    }
}
