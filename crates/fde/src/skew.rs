//! N11: detection of a version skew between the running `fde gate` and the
//! `fde` CLI (or a required version).
//!
//! A long-running Claude Code session keeps the gate binary it started with;
//! rolling out a newer plugin mid-session leaves the gate old while the CLI
//! on `PATH` is new. Every `fde gate` evaluation therefore records its own
//! version in `<state_dir>/gate-seen/<session id>.json`
//! ([`record_gate_seen`]), keyed by the calling session, and [`check`] compares
//! the calling session's own marker with a required version. What another
//! session's gate records does not change the answer. The gate takes the id
//! from the payload's `session_id`, the CLI from `CLAUDE_CODE_SESSION_ID`;
//! only an id that is safe as a file name (the rule of the claims module)
//! builds a path. The older shared `<state_dir>/gate-seen.json` is not read,
//! written or removed: it cannot say which session's gate wrote it.
//!
//! Version comparison is numeric `MAJOR.MINOR.PATCH` and is typed: a version
//! that cannot be parsed is [`Determination::Undetermined`], never collapsed
//! to a bool. [`check`] resolves every undetermined input (no usable calling
//! session id, its marker absent, unreadable, not JSON, no `version`, non-semver version or requirement,
//! unresolvable state dir) to [`Check::Skew`], the restrictive side. A
//! pre-release or build suffix (`1.0.0-rc1`) is not accepted as semver here,
//! so it is skew as well.
//!
//! Not covered: this checks the version the gate last *recorded*, not the
//! files of the deployed plugin; verifying the deployed plugin itself is not
//! implemented.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;
use serde::Serialize;

use crate::{claims, target};

/// Directory of the per-session markers inside the state dir.
pub const MARKER_DIR: &str = "gate-seen";

/// The marker of session `id`, which must be safe as a file name
/// (`claims::safe_id`).
fn marker_path(state_dir: &Path, id: &str) -> PathBuf {
    state_dir.join(MARKER_DIR).join(format!("{id}.json"))
}

/// This binary's own version.
pub const SELF_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Fixed stderr prefix of a skew answer (scripts match on it).
pub const SKEW_PREFIX: &str = "fde: gate-version-skew:";

#[derive(Serialize)]
struct Marker<'a> {
    version: &'a str,
    seen_at: u64,
}

/// Outcome of [`check`]. There is deliberately no `From<bool>`.
pub enum Check {
    /// gate version >= required version.
    Ok { gate: String, required: String },
    /// gate < required, or the comparison could not be decided.
    Skew {
        gate: Option<String>,
        required: String,
        why: String,
    },
}

impl Check {
    /// The line to print: stdout for `Ok`, stderr for `Skew`.
    pub fn message(&self) -> String {
        match self {
            Check::Ok { gate, required } => {
                format!("fde: gate-version-ok: gate={gate} required={required}")
            }
            Check::Skew {
                gate,
                required,
                why,
            } => format!(
                "{SKEW_PREFIX} gate={} required={required}: {why}. \
                 The running gate is older than required (or its version is unknown); \
                 run this in a NEW session (新しいセッションで実行すること) after the plugin rollout.",
                gate.as_deref().unwrap_or("unknown"),
            ),
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Check::Ok { .. })
    }
}

/// Parse strict `X.Y.Z` (three decimal numbers, nothing else).
fn parse(v: &str) -> Determination<[u64; 3]> {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() != 3 {
        return Determination::undetermined(format!("{v:?} is not MAJOR.MINOR.PATCH"));
    }
    let mut out = [0u64; 3];
    for (slot, p) in out.iter_mut().zip(parts) {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Determination::undetermined(format!("{v:?} is not MAJOR.MINOR.PATCH"));
        }
        match p.parse::<u64>() {
            Ok(n) => *slot = n,
            Err(e) => return Determination::undetermined(format!("{v:?}: {e}")),
        }
    }
    Determination::known(out)
}

/// Numeric comparison of `gate` against `required`; unparsable is undetermined.
fn compare(gate: &str, required: &str) -> Determination<Ordering> {
    match (parse(gate), parse(required)) {
        (Determination::Known(g), Determination::Known(r)) => Determination::known(g.cmp(&r)),
        (Determination::Undetermined(why), _) | (_, Determination::Undetermined(why)) => {
            Determination::undetermined(why.as_str().to_string())
        }
    }
}

/// Read the `version` of the marker of session `id` in `state_dir`.
fn read_marker(state_dir: &Path, id: &str) -> Determination<String> {
    let path = marker_path(state_dir, id);
    let raw = match std::fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) => {
            return Determination::undetermined(format!(
                "no readable gate marker {}: {e}",
                path.display()
            ))
        }
    };
    let v: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return Determination::undetermined(format!(
                "gate marker {} is not JSON: {e}",
                path.display()
            ))
        }
    };
    match v.get("version").and_then(|x| x.as_str()) {
        Some(s) => Determination::known(s.to_string()),
        None => Determination::undetermined(format!(
            "gate marker {} has no string `version`",
            path.display()
        )),
    }
}

/// Compare the gate version that session `id` recorded in `state_dir` with
/// `required` (read-only). `id` must be safe as a file name.
fn check_in(state_dir: &Path, id: &str, required: &str) -> Check {
    let gate = match read_marker(state_dir, id) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => {
            return Check::Skew {
                gate: None,
                required: required.to_string(),
                why: why.as_str().to_string(),
            }
        }
    };
    match compare(&gate, required) {
        Determination::Known(Ordering::Less) => Check::Skew {
            why: format!("gate {gate} < required {required}"),
            gate: Some(gate),
            required: required.to_string(),
        },
        Determination::Known(_) => Check::Ok {
            gate,
            required: required.to_string(),
        },
        Determination::Undetermined(why) => Check::Skew {
            gate: Some(gate),
            required: required.to_string(),
            why: why.as_str().to_string(),
        },
    }
}

/// [`check_in`] for the calling session against the resolved state dir; no
/// usable `CLAUDE_CODE_SESSION_ID` and an unresolvable state dir are skew.
pub fn check(required: &str) -> Check {
    let skew = |why: String| Check::Skew {
        gate: None,
        required: required.to_string(),
        why,
    };
    let Some(id) = claims::env_session() else {
        return skew(format!(
            "the calling session is unknown ({} is absent, blank or not usable as a file name), \
             so no gate marker can be chosen",
            claims::SESSION_VAR
        ));
    };
    match target::state_dir() {
        Determination::Known(dir) => check_in(&dir, &id, required),
        Determination::Undetermined(why) => skew(why.as_str().to_string()),
    }
}

/// The session id a gate records under: the payload's `session_id`, trimmed.
/// `Err` when the payload cannot name a usable one, or when a non-blank
/// `CLAUDE_CODE_SESSION_ID` names another session.
fn payload_session(payload: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(payload).map_err(|e| format!("the payload is not JSON: {e}"))?;
    let id = v
        .get("session_id")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .ok_or("the payload has no string `session_id`")?;
    if id.is_empty() || !claims::safe_id(id) {
        return Err("the payload's `session_id` is blank or not usable as a file name".to_string());
    }
    if let Some(env) = std::env::var_os(claims::SESSION_VAR) {
        let env = env.to_string_lossy();
        if !env.trim().is_empty() && env.trim() != id {
            return Err(format!(
                "the payload's `session_id` and {} differ",
                claims::SESSION_VAR
            ));
        }
    }
    Ok(id.to_string())
}

/// Record this binary's version in the marker of the payload's session; no
/// marker is written when the payload names no usable session. Best effort by contract: the
/// caller must not let the result change the gate's decision; the error text
/// is returned so it can be reported on stderr.
pub fn record_gate_seen(payload: &str) -> Result<PathBuf, String> {
    let id = payload_session(payload)?;
    let dir = match target::state_dir() {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => return Err(why.as_str().to_string()),
    };
    let path = marker_path(&dir, &id);
    let markers = dir.join(MARKER_DIR);
    std::fs::create_dir_all(&markers)
        .map_err(|e| format!("cannot create {}: {e}", markers.display()))?;
    let seen_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bytes = serde_json::to_vec(&Marker {
        version: SELF_VERSION,
        seen_at,
    })
    .map_err(|e| format!("cannot serialize the gate marker: {e}"))?;
    match crate::state::write_bytes_atomic(&path, &bytes) {
        Determination::Known(()) => Ok(path),
        Determination::Undetermined(why) => Err(why.as_str().to_string()),
    }
}
