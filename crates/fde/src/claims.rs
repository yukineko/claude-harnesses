//! Multi-session requirement claims (spec fde-multisession R1, R2, R3).
//!
//! * `fde run claim --req ID` records a per-requirement lease for the session
//!   in `CLAUDE_CODE_SESSION_ID` in `<target state dir>/claims.json`, written
//!   under `claims.lock` (ordered after `evidence.lock`; this module never
//!   takes `evidence.lock`).
//! * A lease lives while its holder's heartbeat
//!   (`<target state dir>/heartbeats/<session>`, decimal unix seconds) is at
//!   most [`TTL_SECS`] old. A heartbeat that is missing, unparsable or more
//!   than [`FUTURE_SKEW_SECS`] in the future is undeterminable and the claim
//!   counts as HELD.
//! * `fde run next` hides requirements claimed by other sessions, and
//!   `fde evidence` refuses a requirement held by another session.

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harness_core::verdict::{Determination, Verdict};
use serde::{Deserialize, Serialize};

use crate::target::ResolvedTarget;
use crate::{evidence, git, state};

/// Environment variable carrying the caller's session id.
pub const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
/// Lease time-to-live in seconds (same as session-master).
pub const TTL_SECS: i64 = 900;
/// A heartbeat further in the future than this is undeterminable.
pub const FUTURE_SKEW_SECS: i64 = 60;

#[derive(Debug, Default, Serialize, Deserialize)]
struct ClaimsFile {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    claims: BTreeMap<String, Claim>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Claim {
    session: String,
    claimed_at: i64,
}

/// The caller's session id from the environment, or `None` when absent or blank.
pub fn env_session() -> Option<String> {
    let v = std::env::var(SESSION_VAR).ok()?;
    let t = v.trim();
    if t.is_empty() || !safe_id(t) {
        None
    } else {
        Some(t.to_string())
    }
}

/// Session ids become file names: only a conservative alphabet is accepted.
fn safe_id(s: &str) -> bool {
    !s.starts_with('.')
        && s.len() <= 200
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

fn now_secs() -> Determination<i64> {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => Determination::known(d.as_secs() as i64),
        Err(e) => Determination::undetermined(format!("the clock is before the epoch: {e}")),
    }
}

fn tdir(target: &ResolvedTarget, state_dir: &Path) -> PathBuf {
    state::target_dir(state_dir, &target.state_key)
}

fn claims_path(target: &ResolvedTarget, state_dir: &Path) -> PathBuf {
    tdir(target, state_dir).join("claims.json")
}

fn heartbeat_path(target: &ResolvedTarget, state_dir: &Path, session: &str) -> PathBuf {
    tdir(target, state_dir).join("heartbeats").join(session)
}

/// Best effort: stamp `session`'s heartbeat with the current time. A failure
/// is reported on stderr; the stamp only ever keeps a lease alive.
pub fn refresh_heartbeat(target: &ResolvedTarget, state_dir: &Path, session: &str) {
    if !safe_id(session) {
        return;
    }
    let Determination::Known(now) = now_secs() else {
        return;
    };
    let p = heartbeat_path(target, state_dir, session);
    if let Some(parent) = p.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            let _ = writeln!(
                std::io::stderr(),
                "fde: could not create the heartbeat directory: {e}"
            );
            return;
        }
    }
    if let Determination::Undetermined(why) =
        state::write_bytes_atomic(&p, now.to_string().as_bytes())
    {
        let _ = writeln!(
            std::io::stderr(),
            "fde: could not write the heartbeat: {}",
            why.as_str()
        );
    }
}

/// Refresh the heartbeat of the session in the environment, if any.
pub fn refresh_env(target: &ResolvedTarget, state_dir: &Path) {
    if let Some(s) = env_session() {
        refresh_heartbeat(target, state_dir, &s);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Lease {
    /// Heartbeat fresh enough, or undeterminable: the claim is held.
    Held,
    /// Heartbeat determined and older than the TTL.
    Expired,
}

fn lease_of(target: &ResolvedTarget, state_dir: &Path, holder: &str) -> Lease {
    let Determination::Known(now) = now_secs() else {
        return Lease::Held;
    };
    let text = match std::fs::read_to_string(heartbeat_path(target, state_dir, holder)) {
        Ok(t) => t,
        Err(_) => return Lease::Held,
    };
    let Ok(t) = text.trim().parse::<i64>() else {
        return Lease::Held;
    };
    if t > now + FUTURE_SKEW_SECS {
        return Lease::Held;
    }
    if now - t > TTL_SECS {
        Lease::Expired
    } else {
        Lease::Held
    }
}

fn read_claims(target: &ResolvedTarget, state_dir: &Path) -> Determination<ClaimsFile> {
    match state::read_json::<ClaimsFile>(&claims_path(target, state_dir)) {
        Determination::Known(Some(c)) => Determination::known(c),
        Determination::Known(None) => Determination::known(ClaimsFile::default()),
        Determination::Undetermined(why) => Determination::undetermined(why.as_str().to_string()),
    }
}

/// Requirements claimed by a session other than the caller whose lease is
/// still held. The caller's own claims and expired ones are not hidden.
/// An unreadable claims file is `Undetermined`.
pub fn hidden_for_caller(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Determination<HashSet<String>> {
    let me = env_session();
    let claims = match read_claims(target, state_dir) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => {
            return Determination::undetermined(format!(
                "the claims file cannot be read: {}",
                why.as_str()
            ))
        }
    };
    let mut hidden = HashSet::new();
    for (req, c) in &claims.claims {
        if Some(&c.session) == me.as_ref() {
            continue;
        }
        if lease_of(target, state_dir, &c.session) == Lease::Held {
            hidden.insert(req.clone());
        }
    }
    Determination::known(hidden)
}

/// R3: `None` = the caller may record evidence for `req`. `Some(verdict)` =
/// refuse (`Violation`, naming the holder) or undetermined (no determinable
/// session while claims exist; unreadable claims file).
pub fn evidence_holder_check(
    target: &ResolvedTarget,
    state_dir: &Path,
    req: &str,
) -> Option<Verdict> {
    let claims = match read_claims(target, state_dir) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => {
            return Some(Verdict::undetermined(format!(
                "not recorded: the claims file cannot be read: {}",
                why.as_str()
            )))
        }
    };
    if claims.claims.is_empty() {
        return None;
    }
    let Some(me) = env_session() else {
        return Some(Verdict::undetermined(format!(
            "not recorded: claims exist for this target but {SESSION_VAR} is missing or blank, so the holder check cannot be made"
        )));
    };
    refresh_heartbeat(target, state_dir, &me);
    let c = claims.claims.get(req)?;
    if c.session == me || lease_of(target, state_dir, &c.session) == Lease::Expired {
        return None;
    }
    Some(Verdict::violation(format!(
        "refused: {req} is claimed by session {} (take it over only after its lease expires, or have the owner/master release it); nothing recorded",
        c.session
    )))
}

fn refuse(msg: impl std::fmt::Display) -> i32 {
    let _ = writeln!(std::io::stderr(), "fde: refused: {msg}");
    1
}

fn undet(msg: impl std::fmt::Display) -> i32 {
    let _ = writeln!(std::io::stderr(), "fde: undetermined: {msg}");
    2
}

/// The owner session recorded in `owner.json` (`{"owner": ID}`), if readable.
fn owner_of(target: &ResolvedTarget, state_dir: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Owner {
        owner: String,
    }
    match state::read_json::<Owner>(&tdir(target, state_dir).join("owner.json")) {
        Determination::Known(Some(o)) if !o.owner.trim().is_empty() => Some(o.owner),
        _ => None,
    }
}

/// True only when session-master's state for this repo names `me` as master.
fn is_master(target: &ResolvedTarget, me: &str) -> bool {
    let root = match std::env::var_os("SESSION_MASTER_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => match std::env::var_os("HOME") {
            Some(h) if !h.is_empty() => PathBuf::from(h).join(".session-master"),
            _ => return false,
        },
    };
    let Determination::Known(common) = git::common_dir(&target.root) else {
        return false;
    };
    let Some(common) = common.to_str() else {
        return false;
    };
    let digest =
        sha2::Digest::finalize(sha2::Digest::chain_update(sha2::Sha256::default(), common));
    let key: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let Ok(bytes) = std::fs::read(root.join("groups").join(key).join("state.json")) else {
        return false;
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    v.get("master").and_then(|m| m.as_str()) == Some(me)
}

enum Outcome {
    Done,
    Refused(String),
}

/// `fde run claim --req ID [--release [--force]] [TARGET]`.
pub fn claim(
    target: &ResolvedTarget,
    state_dir: &Path,
    req: &str,
    release: bool,
    force: bool,
) -> i32 {
    let Some(me) = env_session() else {
        return refuse(format!(
            "{SESSION_VAR} is missing, blank or not a plain id: no session to claim for"
        ));
    };
    if force && !release {
        return refuse("--force is only valid together with --release");
    }
    if !release {
        match evidence::phases(target, state_dir) {
            Determination::Known(p) => {
                if !p.requirements.iter().any(|(id, _)| id == req) {
                    return refuse(format!(
                        "{req} is not a requirement of the ratified spec of this target"
                    ));
                }
            }
            Determination::Undetermined(why) => return undet(why.as_str()),
        }
    }
    refresh_heartbeat(target, state_dir, &me);
    let force_ok = force
        && (owner_of(target, state_dir).as_deref() == Some(me.as_str()) || is_master(target, &me));
    let path = claims_path(target, state_dir);
    let lock = tdir(target, state_dir).join("claims.lock");
    let locked = state::locked_update(&lock, state::LOCK_BOUND, || {
        let mut file = match read_claims(target, state_dir) {
            Determination::Known(c) => c,
            Determination::Undetermined(why) => {
                return Determination::undetermined(format!(
                    "the claims file cannot be read: {}",
                    why.as_str()
                ))
            }
        };
        file.schema = 1;
        let existing = file.claims.get(req).cloned();
        if release {
            match existing {
                None => {
                    return Determination::known(Outcome::Refused(format!("{req} is not claimed")))
                }
                Some(c) if c.session == me || force_ok => {
                    file.claims.remove(req);
                }
                Some(c) => {
                    let why = if force {
                        format!("--release --force is for the owner or the session-master only; {req} is held by {}", c.session)
                    } else {
                        format!("{req} is held by session {}, not by you", c.session)
                    };
                    return Determination::known(Outcome::Refused(why));
                }
            }
        } else {
            match existing {
                Some(c)
                    if c.session != me
                        && lease_of(target, state_dir, &c.session) == Lease::Held =>
                {
                    return Determination::known(Outcome::Refused(format!(
                        "{req} is already claimed by session {}",
                        c.session
                    )));
                }
                Some(c) if c.session == me => return Determination::known(Outcome::Done),
                _ => {}
            }
            let Determination::Known(now) = now_secs() else {
                return Determination::undetermined("the clock cannot be read");
            };
            file.claims.insert(
                req.to_string(),
                Claim {
                    session: me.clone(),
                    claimed_at: now,
                },
            );
        }
        match state::write_json_atomic(&path, &file) {
            Determination::Known(()) => Determination::known(Outcome::Done),
            Determination::Undetermined(why) => {
                Determination::undetermined(why.as_str().to_string())
            }
        }
    });
    match locked {
        Determination::Known(Outcome::Done) => 0,
        Determination::Known(Outcome::Refused(why)) => refuse(why),
        Determination::Undetermined(why) => undet(why.as_str()),
    }
}

/// Refresh the heartbeat of the session named in a gate payload, when it holds
/// a claim in the target its `cwd` resolves to. Best effort, never a verdict.
/// A payload session that differs from the env session is not refreshed.
pub fn gate_heartbeat(payload: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return;
    };
    let Some(sid) = v.get("session_id").and_then(|s| s.as_str()) else {
        return;
    };
    let sid = sid.trim();
    if sid.is_empty() || !safe_id(sid) {
        return;
    }
    if let Ok(e) = std::env::var(SESSION_VAR) {
        if !e.trim().is_empty() && e.trim() != sid {
            return;
        }
    }
    let Some(cwd) = v.get("cwd").and_then(|c| c.as_str()) else {
        return;
    };
    let Determination::Known(target) = crate::target::resolve(None, Path::new(cwd)) else {
        return;
    };
    let Determination::Known(state_dir) = crate::target::state_dir() else {
        return;
    };
    if let Determination::Known(c) = read_claims(&target, &state_dir) {
        if c.claims.values().any(|c| c.session == sid) {
            refresh_heartbeat(&target, &state_dir, sid);
        }
    }
}

/// Provisional owner record written by `fde begin` (R4 owns the final form).
pub fn write_owner_if_absent(target: &ResolvedTarget, state_dir: &Path) {
    let Some(me) = env_session() else { return };
    let p = tdir(target, state_dir).join("owner.json");
    if p.exists() {
        return;
    }
    let body = serde_json::json!({"schema": 1, "owner": me, "registered_session": me});
    if let Determination::Undetermined(why) = state::write_json_atomic(&p, &body) {
        let _ = writeln!(
            std::io::stderr(),
            "fde: could not write owner.json: {}",
            why.as_str()
        );
    }
}
