//! `fde remote-apply --ask-id <ID> --answer-file <F>`: apply a signed remote
//! answer (docs/specs/remote-coordination.md §13, R9) to the other human-Ask
//! classes: ratification, push grant, forget, handover.
//!
//! `backlog ask apply-signed` runs this after its own checks and marks the ask
//! answered only on exit 0. fde does not trust that: it re-verifies the
//! signature itself, in process, with the verifier shared with backlog
//! (`harness_core::remote_sig`; no `PATH`-resolved program decides), takes the
//! class and its parameters from the STORED ask record (never from argv or the
//! payload), and writes exactly the record the interactive `fde ask-record`
//! hook writes (the same writer functions), after re-checking the class's
//! local fact. A signed answer whose label is not the class's approve label
//! writes nothing and exits 0 (D R9-Q2). Every failure to read, parse, spawn
//! or compare refuses: no record is written (CLAUDE.md §3).

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::Value;

use crate::{ask, owner};

/// Class of the one marker the stored question carries.
enum Class {
    Ratify {
        key: String,
        fp: String,
        item: String,
    },
    PushGrant(ask::PushGrant),
    Forget {
        key: String,
    },
    Handover {
        key: String,
        to: String,
    },
}

impl Class {
    /// The one answer label that applies this class.
    fn label(&self) -> &'static str {
        match self {
            Class::Ratify { .. } => ask::APPROVE_LABEL,
            Class::PushGrant(_) => ask::PUSH_GRANT_LABEL,
            Class::Forget { .. } => ask::FORGET_LABEL,
            Class::Handover { .. } => owner::HANDOVER_LABEL,
        }
    }
}

/// Apply the answer. `Ok(note)` is exit 0 (applied, or a rejection that
/// writes nothing); `Err(why)` is a refusal that wrote nothing.
pub fn apply(ask_id: &str, answer_file: &Path, state_dir: &Path) -> Result<String, String> {
    let (payload_ask, answer) = read_answer(answer_file)?;
    if payload_ask != ask_id {
        return Err(format!(
            "the signed ask-id {payload_ask:?} is not the ask being applied ({ask_id:?})"
        ));
    }
    let signed = verify_in_process(answer_file)?;
    let (question, stored_fp) = stored_open_question(ask_id)?;
    if signed.question_fp != stored_fp {
        return Err(format!(
            "the signed question-fp {:?} is not the stored ask's question_fp",
            signed.question_fp
        ));
    }
    let class = class_of(&question)?;
    if answer != class.label() {
        return Ok(format!(
            "fde remote-apply: {ask_id} answered {answer:?}: not {:?}, nothing recorded",
            class.label()
        ));
    }
    let session = format!("remote:{ask_id}");
    match class {
        Class::Ratify { key, fp, item } => {
            let now = crate::ratify::registered_spec_fingerprint(state_dir, &key)?;
            if now != fp {
                return Err(format!(
                    "the ask named spec fingerprint {fp} but the registered spec of {key} now \
                     has {now}: it changed after the ask; ask again"
                ));
            }
            ask::record_item(state_dir, &key, fp, item, &session)
        }
        Class::PushGrant(grant) => {
            let (_, rref, sha) = &grant;
            let at = local_ref(rref)?;
            if at != *sha {
                return Err(format!(
                    "{rref} is at {at} here, not {sha}: it moved after the ask; ask again"
                ));
            }
            // F2: the grant lives under the ACCOUNT home (the same one the
            // credential helper reads), never `$HOME`, which a caller sets.
            let home = crate::push_delegate::grant_home().ok_or_else(|| {
                "the account home cannot be determined, so no push grant is written".to_string()
            })?;
            ask::write_push_grant(&grant, &session, Some(&home), ask::now_secs())
        }
        Class::Forget { key } => ask::record_forget(state_dir, &key, &session),
        Class::Handover { key, to } => owner::record_one(state_dir, &key, &to, &session),
    }
}

/// `(ask-id, answer)` of the answer file. Anything unreadable refuses.
fn read_answer(file: &Path) -> Result<(String, String), String> {
    let raw = std::fs::read(file).map_err(|e| format!("answer file {}: {e}", file.display()))?;
    let v: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("answer file is not JSON: {e}"))?;
    let payload = v
        .get("payload")
        .and_then(Value::as_str)
        .ok_or("answer file has no string payload")?;
    Ok((field(payload, "ask-id")?, field(payload, "answer")?))
}

/// The value of the one `<name>: <value>` line of `payload`.
fn field(payload: &str, name: &str) -> Result<String, String> {
    let prefix = format!("{name}: ");
    let mut hits = payload
        .lines()
        .filter_map(|l| l.strip_prefix(prefix.as_str()));
    match (hits.next(), hits.next()) {
        (Some(v), None) if !v.is_empty() => Ok(v.to_string()),
        _ => Err(format!("the payload has no single `{name}` line")),
    }
}

/// Verify the signed answer in this process (harness_core::remote_sig, the
/// verifier `backlog ask apply-signed` also uses): OpenSSH signature against
/// `$HOME/.harness/remote/trusted-keys` by the absolute-path `ssh-keygen`,
/// revocation, machine, expiry, and the nonce not already spent. No `PATH`
/// lookup of any verifier, so a shim cannot stand in for it.
fn verify_in_process(file: &Path) -> Result<harness_core::remote_sig::Payload, String> {
    use harness_core::remote_sig as sig;
    let remote = sig::remote_dir().map_err(|e| format!("{e:#}"))?;
    let v = sig::verify_answer(file, &remote, sig::MachineCheck::IfEnrolled)
        .map_err(|e| format!("signature refused: {e:#}"))?;
    let user = sig::user_remote_dir().map_err(|e| format!("{e:#}"))?;
    let used = sig::read_nonces(&user.join("nonces")).map_err(|e| format!("{e:#}"))?;
    if used.iter().any(|(n, _, _)| *n == v.payload.nonce) {
        return Err("the signed answer's nonce was already used".to_string());
    }
    Ok(v.payload)
}

/// The `question` and `question_fp` of the one stored ask record named
/// `ask_id`, which must be open.
fn stored_open_question(ask_id: &str) -> Result<(String, String), String> {
    if ask_id.is_empty() || ask_id.contains(['/', '\\', '\0']) || ask_id == "." || ask_id == ".." {
        return Err(format!("ask-id {ask_id:?} is not a record name"));
    }
    let asks = harness_core::remote_sig::asks_dir().map_err(|e| format!("{e:#}"))?;
    let rd = std::fs::read_dir(&asks).map_err(|e| format!("read {}: {e}", asks.display()))?;
    let mut hits: Vec<PathBuf> = Vec::new();
    for entry in rd {
        let dir = entry
            .map_err(|e| format!("read {}: {e}", asks.display()))?
            .path();
        if !dir.is_dir() {
            continue;
        }
        let cand = dir.join(format!("{ask_id}.json"));
        match std::fs::symlink_metadata(&cand) {
            Ok(m) if m.is_file() => hits.push(cand),
            Ok(_) => return Err(format!("{} is not a regular file", cand.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("stat {}: {e}", cand.display())),
        }
    }
    let [path] = hits.as_slice() else {
        return Err(format!(
            "{} stored ask records are named {ask_id}",
            hits.len()
        ));
    };
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let rec: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("ask record {} is not valid: {e}", path.display()))?;
    if rec.get("status").and_then(Value::as_str) != Some("open") {
        return Err(format!("the ask {ask_id} is not open"));
    }
    let question = rec
        .get("question")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "the ask record has no question".to_string())?;
    let fp = rec
        .get("question_fp")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "the ask record has no question_fp".to_string())?;
    Ok((question, fp))
}

/// The class of the stored question: exactly one marker of exactly one class.
fn class_of(question: &str) -> Result<Class, String> {
    let mut found: Vec<Class> = Vec::new();
    for (key, fp, item) in ask::markers(question) {
        found.push(Class::Ratify { key, fp, item });
    }
    found.extend(
        ask::push_grant_markers(question)
            .into_iter()
            .map(Class::PushGrant),
    );
    for key in ask::forget_markers(question) {
        found.push(Class::Forget { key });
    }
    for (key, to) in owner::markers(question) {
        found.push(Class::Handover { key, to });
    }
    let mut it = found.into_iter();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(c),
        (None, _) => Err("the stored question carries no usable class marker".into()),
        (Some(_), Some(_)) => Err("the stored question carries more than one class marker".into()),
    }
}

/// What `git rev-parse --verify <ref>` says in the repository at the cwd.
fn local_ref(rref: &str) -> Result<String, String> {
    let mut c = crate::git::path_git()?;
    let out = c
        .args(["rev-parse", "--verify", "--quiet", rref])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git cannot resolve {rref} here ({})", out.status));
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if crate::git::is_commit_id(&s) {
        Ok(s)
    } else {
        Err(format!("git printed {s:?} for {rref}, not a commit id"))
    }
}
