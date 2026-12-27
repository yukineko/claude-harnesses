//! Ratification store: a spec registered and ratified for a target, kept in
//! the state directory (never inside the target, never inside the spec), and
//! identified by a content fingerprint.
//!
//! # State layout
//!
//! Per target, under `<state_dir>/targets/<state_key>/` (see
//! [`crate::state::target_dir`]):
//!
//! * `registration.json` — `{schema, root, spec}`: written by [`begin`]. `spec`
//!   is the canonical absolute path of the draft spec, which lives outside the
//!   target.
//! * `ratification.json` — `{schema: 2, spec, fingerprint, head, dirty}`:
//!   written by [`ratify`]. `fingerprint` is the lowercase hex SHA-256 of the
//!   spec file bytes at ratification time; `spec` repeats the registered spec
//!   path so a ratification left over from a different registration never
//!   counts. `head` is the target HEAD commit at ratification time (40
//!   lowercase hex, [`crate::git::head`]) and `dirty` whether the target work
//!   tree differed from it then ([`crate::git::is_dirty`]: untracked files
//!   count, ignored files do not). When either cannot be determined (e.g. a
//!   repository without commits), nothing is written and `ratify` is
//!   `Undetermined`.
//!
//! [`ratify_delegated`] (`fde ratify --delegated --verdict FILE`, see
//! [`crate::delegate`]) writes the same `ratification.json` plus an optional
//! `delegated` record `{delegated, verifier, author, decision, rationale,
//! verdict_sha256, assumption_count}`, and a byte-identical copy of the
//! verdict as `ratify-verdict.json`. A human [`ratify`] writes no `delegated`
//! record and removes a stale verdict copy.
//!
//! [`forget`] (`fde forget`; the gate denies it to the model unless evidence-free or Ask-approved via `--by-ask`)
//! removes the whole per-target directory, evidence included, without parsing
//! anything in it; it is the only way out for a corrupt registration and for
//! a registered target whose root was deleted ("gone"). [`registered_at`]
//! reads the one registration recorded for an exact root (used by
//! `fde status` to recognise a gone root).
//!
//! Both files are written atomically (temp file + rename). [`begin`] removes
//! any previous `ratification.json` *before* writing the registration, so a
//! (re-)registered target is unratified even if the registration write fails
//! afterwards.
//!
//! A ratification written by an earlier fde (`schema: 1`, `{schema, spec,
//! fingerprint}`, no `head` / `dirty`) is still read: [`status`] answers it
//! exactly as before, and [`observe`] returns it with
//! [`Provenance::Legacy`]. Every evidence operation (recording, `verify`,
//! `report`) refuses a legacy ratification as `Undetermined` and asks the
//! human to re-ratify, because its HEAD is unknown.
//!
//! # Answers
//!
//! Every IO error and every parse error (including an unknown `schema`, a
//! schema-2 ratification without a well-formed `head` / `dirty`, a schema-1
//! one that carries them, a registration whose `root` is not the target, or a
//! malformed fingerprint) is `Undetermined` — never `Ratified`, never
//! `Unratified`.

use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};
use sha2::{Digest, Sha256};

use crate::ask::{AskApproval, ASK_APPROVAL_FILE};
use crate::delegate::{self, Delegation, RatifyMode};
use crate::state;
use crate::target::ResolvedTarget;

/// Phrase of the `Unratified` reason when the spec changed after ratification
/// (`fde evidence` turns it into the R3 spec-signal).
pub(crate) const SPEC_CHANGED: &str = "changed since ratification";
/// Schema version of `registration.json`.
const SCHEMA: u32 = 1;
/// Schema version of `ratification.json` as written now (with `head` /
/// `dirty`).
const RATIFICATION_SCHEMA: u32 = 2;
/// The earlier `ratification.json` schema (no `head` / `dirty`), read as
/// [`Provenance::Legacy`].
const LEGACY_RATIFICATION_SCHEMA: u32 = 1;
pub(crate) const REGISTRATION_FILE: &str = "registration.json";
pub(crate) const RATIFICATION_FILE: &str = "ratification.json";

/// Ratification state of a target, as observed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum Status {
    /// A ratified spec is recorded for the target and its fingerprint matches
    /// the current spec bytes.
    Ratified {
        /// Content fingerprint of the ratified spec.
        fingerprint: String,
        /// The delegation record when the ratification was delegated
        /// (`fde ratify --delegated`); `None` for a human ratification.
        delegated: Option<Delegation>,
    },
    /// Determined not ratified: the target is not registered, is registered
    /// but not ratified, or the spec changed since ratification.
    Unratified {
        /// Why the target is not ratified (for stderr).
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    schema: u32,
    root: PathBuf,
    spec: PathBuf,
    /// Canonical git common dir of the target's repo at registration time
    /// (absent: unknown, e.g. registered by an older fde, or git could not
    /// answer — such a target is never treated as another repo's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repo: Option<PathBuf>,
    /// Unix seconds of `fde begin` (N12). Absent (older fde) or of any other
    /// JSON type (a string, a negative number, ...) reads as `None`, which
    /// never expires the registration (see [`UNRATIFIED_TTL`]).
    #[serde(
        default,
        deserialize_with = "lenient_u64",
        skip_serializing_if = "Option::is_none"
    )]
    registered_at: Option<u64>,
    /// Canonical git top-level of the cwd of `fde begin` (N12): the project
    /// that registered the target. Absent (older fde, or begin ran outside a
    /// git work tree) means the project cannot be determined, so the gate
    /// never lets the model forget it on its own (an Ask approval is required).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registered_from: Option<PathBuf>,
    /// Why `registered_from` is absent when begin could not determine the
    /// project (recorded, not swallowed; informational only — the gate's
    /// decision depends on `registered_from` alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registered_from_undetermined: Option<String>,
    /// Distinguishes this `fde begin` from any other (time in nanoseconds and
    /// the process id), so an Ask approval given under an earlier
    /// registration cannot match this one even within the same second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<String>,
}

/// An unratified registration with no evidence older than this has expired:
/// the gate no longer guards it and `fde status` says `失効` (N12). Ratified
/// or evidenced registrations never expire.
pub const UNRATIFIED_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// `Some(n)` only for a JSON non-negative integer; every other value (or
/// type) reads as `None` instead of making the whole registration unreadable.
fn lenient_u64<'de, D>(d: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = <serde_json::Value as serde::Deserialize>::deserialize(d)?;
    Ok(v.as_u64())
}

/// `ratification.json` of either schema: `head` / `dirty` are present in
/// schema 2 and absent in schema 1 (checked by [`read_ratification`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Ratification {
    schema: u32,
    spec: PathBuf,
    fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dirty: Option<bool>,
    /// Present only for a delegated ratification (schema 2 only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delegated: Option<Delegation>,
    /// Present only for a ratification taken on a recorded AskUserQuestion
    /// approval (`fde ratify --by-ask`, user ruling 2026-12-11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked: Option<AskApproval>,
    /// Requirement fingerprints of the ratified spec (spec fde-change); absent
    /// in a ratification written by fde 0.1.96 or earlier (nothing is then
    /// carried over from it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requirements: Option<Vec<crate::change::ReqFp>>,
    /// RED records of the previous ratification carried into this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    carried: Vec<crate::change::CarriedRec>,
    /// What changed against the previous ratification, when it was decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    change: Option<crate::change::ChangeNote>,
}

/// The target commit a ratification was taken at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provenance {
    /// Recorded at ratification time (schema 2).
    Recorded {
        /// Target HEAD commit (40 lowercase hex).
        head: String,
        /// Whether the target work tree differed from `head` then.
        dirty: bool,
    },
    /// A schema-1 ratification written before HEAD was recorded: its commit is
    /// unknown, so no evidence can be placed on the ratified history.
    Legacy,
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn fingerprint(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

/// `Clean`: the check/write ran to completion with nothing to refuse. Only
/// called on the observed-success path.
fn recorded() -> Verdict {
    Verdict::from_findings(Vec::new())
}

fn is_fingerprint(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Canonicalize a user-supplied spec path. `Known(None)` = it does not exist
/// (a determined refusal for the caller); other failures are `Undetermined`.
fn canonical_spec(spec: &Path) -> Determination<Option<PathBuf>> {
    match std::fs::canonicalize(spec) {
        Ok(p) => Determination::known(Some(p)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::known(None),
        Err(e) => Determination::undetermined(format!(
            "spec {} cannot be canonicalized: {e}",
            spec.display()
        )),
    }
}

/// Refuse to write state when the state directory is inside the target
/// (`Violation`); `Undetermined` when that cannot be decided.
pub(crate) fn state_outside_target(target: &ResolvedTarget, state_dir: &Path) -> Verdict {
    let effective = match std::fs::canonicalize(state_dir) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => state_dir.to_path_buf(),
        Err(e) => {
            return Verdict::undetermined(format!(
                "state directory {} cannot be canonicalized: {e}",
                state_dir.display()
            ))
        }
    };
    if effective.starts_with(&target.root) {
        return Verdict::violation(format!(
            "refused: the state directory {} is inside the target {}",
            effective.display(),
            target.root.display()
        ));
    }
    recorded()
}

/// Read the registration file `path`: `Known(None)` when absent, `Known(Some)`
/// when it parses with the current schema, `Undetermined` otherwise.
fn read_registration_file(path: &Path) -> Determination<Option<Registration>> {
    let reg: Registration = match state::read_json(path) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Determination::known(None),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if reg.schema != SCHEMA {
        return Determination::undetermined(format!(
            "registration {} has unknown schema {}{}",
            path.display(),
            reg.schema,
            crate::schema_hint::newer_schema_hint(u64::from(reg.schema), SCHEMA)
        ));
    }
    Determination::known(Some(reg))
}

/// Every target registered (by [`begin`]) under `state_dir`, sorted by root.
///
/// Enumerates `registration.json` of every scope
/// (`<state_dir>/<uid>/<repo-key>/targets/*`) plus the unmigrated legacy
/// `<state_dir>/targets/*` (see [`crate::state::scoped`]).
///
/// * `Known(vec![])` — the `targets` directory does not exist (`NotFound`),
///   i.e. nothing was ever registered; or it holds no registration.
/// * `Known(targets)` — every per-target directory was read; a directory
///   without `registration.json` is not registered and is skipped, and a
///   non-directory entry of `targets/` is skipped (registrations only live
///   in per-target directories).
/// * `Undetermined` — the directory listing (or any entry's metadata) cannot
///   be read, or ANY registration is unreadable, corrupt, has an unknown
///   schema, a non-absolute root, or sits under a directory whose name is not
///   the state key of its root. One bad registration makes the whole answer
///   undetermined: its root is unknown, so no path can be shown to lie
///   outside it. Such a registration is removed only by [`forget`]
///   (`fde forget`), which does not parse it.
///
/// A registered target whose root no longer exists ("gone") is listed like
/// any other; whether its root exists is not checked here (the gate does it
/// with [`crate::target::presence`]).
#[track_caller]
pub fn registered_targets(state_dir: &Path) -> Determination<Vec<ResolvedTarget>> {
    // Fail-closed (dbf69054): the protection set is EVERY scope of the state dir plus the
    // unmigrated legacy dir, not the cwd's scope (see `state::scoped`). A key present in
    // both is one target (the scoped copy is listed first and wins).
    let roots = match state::scoped::target_roots(state_dir) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut targets: Vec<ResolvedTarget> = Vec::new();
    for dir in roots {
        match targets_in(&dir) {
            Determination::Known(found) => {
                for t in found {
                    if !targets.iter().any(|x| x.state_key == t.state_key) {
                        targets.push(t);
                    }
                }
            }
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        }
    }
    targets.sort_by(|a, b| a.root.cmp(&b.root));
    Determination::known(targets)
}

/// Registrations directly under one `targets` directory (see [`registered_targets`]).
#[track_caller]
fn targets_in(dir: &Path) -> Determination<Vec<ResolvedTarget>> {
    let listing = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Determination::known(vec![]),
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot list registered targets in {}: {e}",
                dir.display()
            ))
        }
    };
    let mut targets = Vec::new();
    for entry in listing {
        let entry = match entry {
            Ok(en) => en,
            Err(e) => {
                return Determination::undetermined(format!(
                    "cannot list registered targets in {}: {e}",
                    dir.display()
                ))
            }
        };
        let path = entry.path();
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => continue,
            // Vanished atomic-writer temp file (see `state::is_atomic_tmp_name`): never a target.
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && state::is_atomic_tmp_name(&entry.file_name()) =>
            {
                continue
            }
            Err(e) => {
                return Determination::undetermined(format!(
                    "cannot stat state entry {}: {e}",
                    path.display()
                ))
            }
        }
        let reg_path = path.join(REGISTRATION_FILE);
        let reg = match read_registration_file(&reg_path) {
            Determination::Known(Some(r)) => r,
            Determination::Known(None) => continue,
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        };
        if !reg.root.is_absolute() {
            return Determination::undetermined(format!(
                "registration {} names a non-absolute root {}",
                reg_path.display(),
                reg.root.display()
            ));
        }
        let key = crate::target::state_key(&reg.root);
        if entry.file_name().to_str() != Some(key.as_str()) {
            return Determination::undetermined(format!(
                "registration {} names root {}, whose state key is not its directory name",
                reg_path.display(),
                reg.root.display()
            ));
        }
        targets.push(ResolvedTarget {
            root: reg.root,
            state_key: key,
        });
    }
    targets.sort_by(|a, b| a.root.cmp(&b.root));
    Determination::known(targets)
}

/// The repo (canonical git common dir) recorded at registration for the
/// target with state key `key`. `Known(None)` = none recorded (legacy or git
/// could not answer then); `Undetermined` = registration unreadable.
#[track_caller]
pub fn registered_repo(state_dir: &Path, key: &str) -> Determination<Option<PathBuf>> {
    let path = state::target_dir(state_dir, key).join(REGISTRATION_FILE);
    match read_registration_file(&path) {
        Determination::Known(Some(reg)) => Determination::known(reg.repo),
        Determination::Known(None) => {
            Determination::undetermined(format!("registration {} vanished", path.display()))
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The target registered with exactly the root `candidate`, read from
/// `<state_dir>/targets/<state_key(candidate)>/registration.json` alone (no
/// listing, no other registration consulted).
///
/// * `Known(None)` — no registration under that key.
/// * `Known(Some(t))` — registered, and its recorded root is `candidate`.
/// * `Undetermined` — unreadable / corrupt / unknown schema, or a recorded
///   root that is not `candidate`.
#[track_caller]
pub fn registered_at(state_dir: &Path, candidate: &Path) -> Determination<Option<ResolvedTarget>> {
    let key = crate::target::state_key(candidate);
    let path = state::target_dir(state_dir, &key).join(REGISTRATION_FILE);
    match read_registration_file(&path) {
        Determination::Known(None) => Determination::known(None),
        Determination::Known(Some(reg)) if reg.root == candidate => {
            Determination::known(Some(ResolvedTarget {
                root: reg.root,
                state_key: key,
            }))
        }
        Determination::Known(Some(reg)) => Determination::undetermined(format!(
            "registration {} names root {}, not {}",
            path.display(),
            reg.root.display(),
            candidate.display()
        )),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Remove the state files of `root` under `<state_dir>/targets/<state_key>/`
/// (registration, ratification, evidence, approvals) — `fde forget`. The
/// files in it are not parsed, so a corrupt registration is removable too.
/// Nothing outside the state directory is touched (never the target), and
/// `target.toml` (the human's setting) is never moved, renamed, deleted or
/// recreated.
///
/// Order: every state file except `target.toml` is deleted first and
/// `registration.json` LAST. While `registration.json` exists the target is
/// still registered, so a failure part-way leaves "registered, with some
/// state files already gone" (the restrictive side: the gate keeps guarding
/// the target, and a deleted ratification reads as unratified). It never
/// leaves state files without a registration.
///
/// * `Clean` — removed.
/// * `Violation` — refused: no state directory for that key (not registered).
/// * `Undetermined` — the state directory cannot be stat'ed, listed, or is
///   not a directory, or a state file could not be deleted (the target is
///   then still registered); the reason says which.
#[track_caller]
pub fn forget(state_dir: &Path, root: &Path, state_key: &str) -> Verdict {
    let dir = state::target_dir(state_dir, state_key);
    let first = forget_at(&dir, root);
    // A migrated target leaves its original in the legacy `<state>/targets/<key>` (dbf69054);
    // forgetting must remove that too, or the legacy copy would register the target again.
    let legacy = state_dir.join("targets").join(state_key);
    if legacy != dir && std::fs::symlink_metadata(&legacy).is_ok() && !first.blocks() {
        return forget_at(&legacy, root);
    }
    first
}

#[track_caller]
fn forget_at(dir: &Path, root: &Path) -> Verdict {
    let dir = dir.to_path_buf();
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Verdict::undetermined(format!(
                "state entry {} for {} is not a directory; nothing was removed",
                dir.display(),
                root.display()
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Verdict::violation(format!(
                "refused: target {} is not registered (no state directory {})",
                root.display(),
                dir.display()
            ))
        }
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot stat state directory {}: {e}; nothing was removed",
                dir.display()
            ))
        }
    }
    // S6: `target.toml` is the human's setting, not registration state; forget
    // leaves it where it is. An entry holding nothing else is not a
    // registration at all.
    let keep_name = crate::delegate::CONFIG_FILE;
    let keep_present = match std::fs::symlink_metadata(dir.join(keep_name)) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot stat {keep_name} in {}: {e}; nothing was removed",
                dir.display()
            ))
        }
    };
    if keep_present {
        match std::fs::read_dir(&dir) {
            Ok(rd) => {
                let mut only_config = true;
                for en in rd {
                    match en {
                        Ok(en) if en.file_name() == keep_name => {}
                        Ok(_) => only_config = false,
                        Err(e) => {
                            return Verdict::undetermined(format!(
                                "cannot list {}: {e}; nothing was removed",
                                dir.display()
                            ))
                        }
                    }
                }
                if only_config {
                    return Verdict::violation(format!(
                        "refused: target {} is not registered ({} holds only {keep_name}, \
                         the human's setting, which fde forget never touches)",
                        root.display(),
                        dir.display()
                    ));
                }
            }
            Err(e) => {
                return Verdict::undetermined(format!(
                    "cannot list {}: {e}; nothing was removed",
                    dir.display()
                ))
            }
        }
    }
    // Delete every state entry except the human's setting, and delete the
    // registration LAST: while `registration.json` exists the target is still
    // registered (the gate keeps guarding it), so a failure part-way leaves
    // exactly that, never registration-less state files.
    let mut names: Vec<std::ffi::OsString> = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(rd) => {
            for en in rd {
                match en {
                    Ok(en) => names.push(en.file_name()),
                    Err(e) => {
                        return Verdict::undetermined(format!(
                            "cannot list {}: {e}; nothing was removed",
                            dir.display()
                        ))
                    }
                }
            }
        }
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot list {}: {e}; nothing was removed",
                dir.display()
            ))
        }
    }
    let reg_name = std::ffi::OsString::from(REGISTRATION_FILE);
    let had_registration = names.contains(&reg_name);
    // R4: owner.json is removed LAST (after registration.json), so a forget
    // that fails part-way can leave an owner.json without a registration
    // (harmless: `fde begin` overwrites it) but never a registration without
    // its owner.json. Both are removed as files: a directory in their place is
    // not state fde wrote, and fails the forget rather than being swept away.
    let owner_name = std::ffi::OsString::from(crate::owner::OWNER_FILE);
    let had_owner = names.contains(&owner_name);
    names.retain(|n| n.as_os_str() != keep_name && *n != reg_name && *n != owner_name);
    if had_registration {
        names.push(reg_name);
    }
    if had_owner {
        names.push(owner_name.clone());
    }
    for name in &names {
        let path = dir.join(name);
        let strict = *name == reg_name_os() || *name == owner_name;
        let removed = match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() && !strict => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path),
            Err(e) => Err(e),
        };
        if let Err(e) = removed {
            return Verdict::undetermined(format!(
                "cannot remove {} of {}: {e}; the target stays registered while {REGISTRATION_FILE} \
                 exists (some other state files may already be gone; fix the cause and run \
                 `fde forget` again)",
                path.display(),
                root.display()
            ));
        }
    }
    if keep_present {
        eprintln!(
            "fde forget: {} was left in place ({}): it is the human's setting, not registration \
             state; a later `fde begin` finds it again",
            keep_name,
            dir.join(keep_name).display()
        );
    } else if let Err(e) = std::fs::remove_dir(&dir) {
        // The registration is already gone; an empty directory is not one.
        eprintln!(
            "fde forget: the registration is removed, but the empty directory {} was left: {e}",
            dir.display()
        );
    }
    recorded()
}

fn reg_name_os() -> std::ffi::OsString {
    std::ffi::OsString::from(REGISTRATION_FILE)
}

/// The registration time (unix seconds) of `target`, for `fde run stall`
/// (fde-t8). `Undetermined` when the target is not registered, the
/// registration cannot be read, or it has no readable `registered_at` (a
/// missing or non-integer value is not a time, never a default).
#[track_caller]
pub fn registered_at_secs(target: &ResolvedTarget, state_dir: &Path) -> Determination<u64> {
    match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => match r.registered_at {
            Some(t) => Determination::known(t),
            None => Determination::undetermined(format!(
                "the registration of {} has no readable registered_at, so the idle time cannot be counted",
                target.root.display()
            )),
        },
        Determination::Known(None) => Determination::undetermined(format!(
            "target {} is not registered (run `fde begin` first)",
            target.root.display()
        )),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The spec path `fde begin` registered for `target` (`fde questions`).
/// `Undetermined` when the target is not registered or the registration is
/// unreadable.
pub fn registered_spec_path(target: &ResolvedTarget, state_dir: &Path) -> Determination<PathBuf> {
    match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => Determination::known(r.spec),
        Determination::Known(None) => Determination::undetermined(format!(
            "target {} is not registered (run `fde begin` first)",
            target.root.display()
        )),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

fn read_registration(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Determination<Option<Registration>> {
    let path = state::target_dir(state_dir, &target.state_key).join(REGISTRATION_FILE);
    let reg = match read_registration_file(&path) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Determination::known(None),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if reg.root != target.root {
        return Determination::undetermined(format!(
            "registration {} names root {}, not the target {}",
            path.display(),
            reg.root.display(),
            target.root.display()
        ));
    }
    Determination::known(Some(reg))
}

fn read_ratification(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Determination<Option<(Ratification, Provenance)>> {
    let path = state::target_dir(state_dir, &target.state_key).join(RATIFICATION_FILE);
    let rat: Ratification = match state::read_json(&path) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Determination::known(None),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let provenance = match (rat.schema, &rat.head, rat.dirty) {
        (RATIFICATION_SCHEMA, Some(head), Some(dirty)) if crate::git::is_commit_id(head) => {
            Provenance::Recorded {
                head: head.clone(),
                dirty,
            }
        }
        (RATIFICATION_SCHEMA, _, _) => {
            return Determination::undetermined(format!(
                "ratification {} (schema {RATIFICATION_SCHEMA}) lacks a well-formed head \
                 (40 lowercase hex) and dirty flag: head {:?}, dirty {:?}",
                path.display(),
                rat.head,
                rat.dirty
            ))
        }
        (LEGACY_RATIFICATION_SCHEMA, None, None) if rat.delegated.is_none() => Provenance::Legacy,
        (LEGACY_RATIFICATION_SCHEMA, _, _) => {
            return Determination::undetermined(format!(
                "ratification {} has schema {LEGACY_RATIFICATION_SCHEMA} but carries head/dirty \
                 fields (or a delegation record) that schema never had",
                path.display()
            ))
        }
        (other, _, _) => {
            return Determination::undetermined(format!(
                "ratification {} has unknown schema {other}{}",
                path.display(),
                crate::schema_hint::newer_schema_hint(u64::from(other), RATIFICATION_SCHEMA)
            ))
        }
    };
    if !is_fingerprint(&rat.fingerprint) {
        return Determination::undetermined(format!(
            "ratification {} holds a malformed fingerprint {:?}",
            path.display(),
            rat.fingerprint
        ));
    }
    Determination::known(Some((rat, provenance)))
}

/// Register `target` with the draft `spec` under `state_dir`; the target is
/// unratified afterwards.
///
/// * `Clean` — registered.
/// * `Violation` — refused: the spec does not exist, is not a regular file,
///   lives inside the target, or the state directory is inside the target.
/// * `Undetermined` — anything that could not be read, decided or written,
///   and a spec the later stages would refuse: before anything is changed the
///   spec goes through the readers they use (`evidence::requirement_ids_of`,
///   `delegate::read_assumptions`, `ask::spec_items`); one that refuses leaves
///   nothing registered and an existing registration untouched.
#[track_caller]
pub fn begin(target: &ResolvedTarget, spec: &Path, state_dir: &Path) -> Verdict {
    // R4: the registrant becomes the owner; without a determinable session id
    // nothing is registered.
    let Some(session) = crate::owner::session_id() else {
        return Verdict::violation(
            "refused: `fde begin` needs the calling session id (CLAUDE_CODE_SESSION_ID is absent \
             or blank); nothing was registered",
        );
    };
    let spec = match canonical_spec(spec) {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => {
            return Verdict::violation(format!("refused: spec {} does not exist", spec.display()))
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    match std::fs::metadata(&spec) {
        Ok(m) if m.is_file() => {}
        Ok(_) => {
            return Verdict::violation(format!(
                "refused: spec {} is not a regular file",
                spec.display()
            ))
        }
        Err(e) => {
            return Verdict::undetermined(format!("cannot stat spec {}: {e}", spec.display()))
        }
    }
    if spec.starts_with(&target.root) {
        return Verdict::violation(format!(
            "refused: spec {} is inside the target {}; it must live outside it",
            spec.display(),
            target.root.display()
        ));
    }
    match state_outside_target(target, state_dir) {
        Verdict::Clean(_) => {}
        other => return other,
    }
    // Refuse a spec the later stages would refuse (R2): the same three readers
    // evidence / delegate / ask apply to it, before anything is changed, so a
    // refused begin leaves an existing registration untouched.
    let spec_bytes = match std::fs::read(&spec) {
        Ok(b) => b,
        Err(e) => {
            return Verdict::undetermined(format!("cannot read spec {}: {e}", spec.display()))
        }
    };
    if let Determination::Undetermined(why) =
        crate::evidence::requirement_ids_of(&spec, &spec_bytes)
    {
        return Verdict::undetermined(format!("refused: spec check (requirement ids): {why}"));
    }
    if let Determination::Undetermined(why) = delegate::read_assumptions(&spec, &spec_bytes) {
        return Verdict::undetermined(format!("refused: spec check (assumptions): {why}"));
    }
    if let Determination::Undetermined(why) = crate::ask::spec_items(&spec_bytes) {
        return Verdict::undetermined(format!("refused: spec check (items): {why}"));
    }
    if let Determination::Undetermined(why) = crate::platforms::declared_of(&spec, &spec_bytes) {
        return Verdict::undetermined(format!("refused: spec check (platforms): {why}"));
    }
    if let Determination::Undetermined(why) = crate::kind::guards_of(&spec, &spec_bytes) {
        return Verdict::undetermined(format!("refused: spec check (kind): {why}"));
    }
    let dir = state::target_dir(state_dir, &target.state_key);
    // d99cf306: re-registering an ALREADY registered target is an owner-gated
    // action: another session's begin must not take over owner.json (ownership
    // moves only through `fde run handover`). A leftover owner.json with no
    // registration is not guarded (a fresh registration).
    match std::fs::symlink_metadata(dir.join(REGISTRATION_FILE)) {
        Ok(_) => {
            if let Err(why) =
                crate::owner::authorize(state_dir, &target.state_key, &target.root, "begin")
            {
                return Verdict::violation(why);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Verdict::undetermined(format!(
                "refused: cannot determine whether {} is already registered: {e}",
                target.root.display()
            ))
        }
    }
    // Unratify first: a failed registration write below then leaves the
    // target unratified, never ratified against a stale record.
    if let Determination::Undetermined(why) = state::remove_if_present(&dir.join(RATIFICATION_FILE))
    {
        return why.into_verdict();
    }
    // A target whose repo identity cannot be determined is not registered
    // (fail-closed): the gate's per-repo scoping needs it recorded.
    let repo = match crate::git::common_dir(&target.root) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let (from_project, from_why) = match std::env::current_dir() {
        Ok(c) => match crate::git::show_toplevel(&c) {
            Determination::Known(p) => (Some(p), None),
            Determination::Undetermined(why) => (None, Some(why.to_string())),
        },
        Err(e) => (None, Some(format!("cwd unreadable: {e}"))),
    };
    let reg = Registration {
        schema: SCHEMA,
        root: target.root.clone(),
        spec,
        repo: Some(repo),
        registered_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs()),
        // Outside a git work tree (or cwd unreadable) the project is not
        // determined: recorded as absent, which keeps `fde forget`
        // human-only for this registration (restrictive side).
        registered_from: from_project.clone(),
        registered_from_undetermined: from_why,
        nonce: Some(format!(
            "{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            std::process::id()
        )),
    };
    // owner.json BEFORE registration.json: if it cannot be written, nothing is
    // registered.
    if let Determination::Undetermined(why) =
        crate::owner::write_registrant(state_dir, &target.state_key, &session)
    {
        return why.into_verdict();
    }
    match state::write_json_atomic(&dir.join(REGISTRATION_FILE), &reg) {
        Determination::Known(()) => recorded(),
        Determination::Undetermined(why) => why.into_verdict(),
    }
}

/// Record the registered spec of `target` as ratified under `state_dir`, with
/// the fingerprint of its current bytes and the target HEAD commit and dirty
/// flag observed now. When `spec` is given it must name the registered spec.
///
/// * `Clean` — recorded.
/// * `Violation` — refused: the target is not registered, or `spec` is not the
///   registered spec (or does not exist).
/// * `Undetermined` — anything that could not be read, decided or written,
///   including a target HEAD or dirty flag that cannot be determined (e.g. a
///   repository without commits). Nothing is written then.
#[track_caller]
pub fn ratify(target: &ResolvedTarget, spec: Option<&Path>, state_dir: &Path) -> Verdict {
    ratify_inner(target, spec, state_dir, None)
}

/// Whether `state_key` names a registered target (its registration file
/// exists). Used by `fde ask-record`; `false` on anything unreadable (it then
/// records nothing, the restrictive side).
pub fn is_registered_key(state_dir: &Path, state_key: &str) -> bool {
    state::target_dir(state_dir, state_key)
        .join(REGISTRATION_FILE)
        .is_file()
}

/// SHA-256 of the registered spec's CURRENT bytes for `state_key` (the
/// fingerprint a `[fde-ratify <key> <fp> <item>]` ask must still name).
/// `Err` when the key is not registered or anything is unreadable.
pub fn registered_spec_fingerprint(state_dir: &Path, state_key: &str) -> Result<String, String> {
    let path = state::target_dir(state_dir, state_key).join(REGISTRATION_FILE);
    match read_registration_file(&path) {
        Determination::Known(Some(reg)) => match std::fs::read(&reg.spec) {
            Ok(b) => Ok(fingerprint(&b)),
            Err(e) => Err(format!(
                "cannot read the registered spec {}: {e}",
                reg.spec.display()
            )),
        },
        Determination::Known(None) => {
            Err(format!("no registered target has state key {state_key}"))
        }
        Determination::Undetermined(why) => Err(why.as_str().to_string()),
    }
}

/// SHA-256 of the registration file's bytes under `state_key`: identifies one
/// `fde begin` (its `nonce` differs on every begin). `None` when unreadable.
pub fn registration_fingerprint(state_dir: &Path, state_key: &str) -> Option<String> {
    std::fs::read(state::target_dir(state_dir, state_key).join(REGISTRATION_FILE))
        .ok()
        .map(|b| fingerprint(&b))
}

/// Removal on a recorded human Ask approval (the `--by-ask` form of the
/// registration removal): removes only when the approval (see [`crate::ask`])
/// was given under the *current* registration. Anything else (no approval, a
/// stale one, unreadable) removes nothing: `Violation` / `Undetermined`.
#[track_caller]
pub fn forget_by_ask(state_dir: &Path, root: &Path, state_key: &str) -> Verdict {
    let approval = match crate::ask::read_forget(state_dir, state_key) {
        Determination::Known(Some(a)) => a,
        Determination::Known(None) => {
            return Verdict::violation(format!(
                "refused: no removal approval is recorded for {}: ask the human with \
                 AskUserQuestion (question carrying `[fde-forget {state_key}]`, option `{}`) first",
                root.display(),
                crate::ask::FORGET_LABEL
            ))
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    match registration_fingerprint(state_dir, state_key) {
        Some(fp) if fp == approval.registration => forget(state_dir, root, state_key),
        Some(_) => Verdict::violation(format!(
            "refused: the removal approval for {} was given under an earlier registration; ask again",
            root.display()
        )),
        None => Verdict::undetermined(format!(
            "cannot read the registration of {} to match the removal approval; nothing was removed",
            root.display()
        )),
    }
}

/// `fde ratify --by-ask [TARGET]`: ratify on the recorded AskUserQuestion
/// approval (see [`crate::ask`]). Refused (`Violation`, nothing written) when
/// no approval is recorded, when it approved another spec fingerprint, or
/// when it predates the registration; the approval is consumed on use.
#[track_caller]
pub fn ratify_by_ask(target: &ResolvedTarget, state_dir: &Path) -> Verdict {
    let approval = match crate::ask::read(state_dir, &target.state_key) {
        Determination::Known(Some(a)) => a,
        Determination::Known(None) => {
            return Verdict::violation(format!(
                "refused: no Ask approval is recorded for {}: ask the human with \
                 AskUserQuestion (question carrying `[fde-ratify {} <spec sha256>]`, \
                 option `{}`) first",
                target.root.display(),
                target.state_key,
                crate::ask::APPROVE_LABEL
            ))
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    ratify_inner(target, None, state_dir, Some(&approval))
}

#[track_caller]
fn ratify_inner(
    target: &ResolvedTarget,
    spec: Option<&Path>,
    state_dir: &Path,
    ask: Option<&AskApproval>,
) -> Verdict {
    let reg = match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => {
            return Verdict::violation(format!(
                "refused: target {} is not registered (run `fde begin` first)",
                target.root.display()
            ))
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    if let Some(given) = spec {
        match canonical_spec(given) {
            Determination::Known(Some(p)) if p == reg.spec => {}
            Determination::Known(Some(p)) => {
                return Verdict::violation(format!(
                    "refused: spec {} is not the registered spec {}",
                    p.display(),
                    reg.spec.display()
                ))
            }
            Determination::Known(None) => {
                return Verdict::violation(format!(
                    "refused: spec {} does not exist",
                    given.display()
                ))
            }
            Determination::Undetermined(why) => return why.into_verdict(),
        }
    }
    match state_outside_target(target, state_dir) {
        Verdict::Clean(_) => {}
        other => return other,
    }
    let head = match crate::git::head(&target.root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "cannot ratify {}: the target HEAD commit cannot be determined (a ratification \
                 needs a commit to record): {}",
                target.root.display(),
                why.as_str()
            ))
        }
    };
    let dirty = match crate::git::is_dirty(&target.root) {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "cannot ratify {}: whether the target work tree is dirty cannot be determined: {}",
                target.root.display(),
                why.as_str()
            ))
        }
    };
    let bytes = match std::fs::read(&reg.spec) {
        Ok(b) => b,
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot read the registered spec {}: {e}",
                reg.spec.display()
            ))
        }
    };
    // fde-delegate-all R8: a spec whose `depends_on` names an unknown id does
    // not ratify. Only that check: a spec that does not parse keeps its
    // earlier behaviour here.
    if let Some(why) = crate::evidence::unknown_depends_on(&reg.spec, &bytes) {
        return Verdict::undetermined(format!("refused: spec check (depends_on): {why}"));
    }
    let fp = fingerprint(&bytes);
    let dir = state::target_dir(state_dir, &target.state_key);
    if let Some(a) = ask {
        let items = match crate::ask::spec_items(&bytes) {
            Determination::Known(i) => i,
            Determination::Undetermined(why) => {
                return Verdict::undetermined(format!(
                    "cannot list the items of spec {} to check their Ask approvals: {}",
                    reg.spec.display(),
                    why.as_str()
                ))
            }
        };
        let missing: Vec<&str> = items
            .iter()
            .filter(|i| !a.items.contains(i))
            .map(String::as_str)
            .collect();
        if a.fingerprint == fp && !missing.is_empty() {
            return Verdict::violation(format!(
                "refused: each spec item needs its own Ask approval (one question per item, \
                 marker `[fde-ratify {} {} <item>]`); not yet approved: {}",
                target.state_key,
                fp,
                missing.join(", ")
            ));
        }
        if registration_fingerprint(state_dir, &target.state_key).as_deref()
            != Some(a.registration.as_str())
        {
            return Verdict::violation(format!(
                "refused: the Ask approval was given under an earlier registration of {} \
                 (`fde begin` ran again since): ask again",
                target.root.display()
            ));
        }
        if a.fingerprint != fp {
            return Verdict::violation(format!(
                "refused: the Ask approval was given for spec fingerprint {} but the registered \
                 spec {} now has {} (it changed after the approval): ask again",
                a.fingerprint,
                reg.spec.display(),
                fp
            ));
        }
        match reg.registered_at {
            Some(at) if a.recorded_at >= at => {}
            _ => {
                return Verdict::violation(format!(
                    "refused: the Ask approval (recorded_at {}) is not later than the \
                     registration of {} (registered_at {:?}): ask again",
                    a.recorded_at,
                    target.root.display(),
                    reg.registered_at
                ))
            }
        }
        // Consume the approval before recording: a failure after this point
        // needs a new Ask (restrictive side), never a reused one.
        if let Determination::Undetermined(why) =
            state::remove_if_present(&dir.join(ASK_APPROVAL_FILE))
        {
            return why.into_verdict();
        }
    }
    let plan = change_plan(target, state_dir, &bytes, &fp, &head);
    let rat = Ratification {
        schema: RATIFICATION_SCHEMA,
        spec: reg.spec,
        fingerprint: fp,
        head: Some(head),
        dirty: Some(dirty),
        delegated: None,
        asked: ask.cloned(),
        requirements: plan.requirements.clone(),
        carried: plan.carried.clone(),
        change: plan.note.clone(),
    };
    // A human ratification carries no verdict: drop a stale copy left by an
    // earlier delegated one (its sha256 would no longer match anyway).
    if let Determination::Undetermined(why) =
        state::remove_if_present(&dir.join(delegate::VERDICT_FILE))
    {
        return why.into_verdict();
    }
    let path = dir.join(RATIFICATION_FILE);
    match state::write_json_atomic(&path, &rat) {
        Determination::Known(()) => {
            plan.announce(ask.is_some());
            recorded()
        }
        Determination::Undetermined(why) => why.into_verdict(),
    }
}

/// The carry-over plan (spec fde-change) of a ratification of `bytes` at
/// `head`, against the ratification now on disk (read before it is replaced).
fn change_plan(
    target: &ResolvedTarget,
    state_dir: &Path,
    bytes: &[u8],
    fp: &str,
    head: &str,
) -> crate::change::Plan {
    let path = state::target_dir(state_dir, &target.state_key).join(RATIFICATION_FILE);
    // The old file is first read as strictly as everything else reads it: one
    // that fde itself reports corrupt carries nothing (cannot decide).
    let old = match read_ratification(target, state_dir) {
        Determination::Known(None) => crate::change::Old::Absent,
        Determination::Undetermined(why) => crate::change::Old::Unreadable(why.as_str().to_owned()),
        Determination::Known(Some(_)) => crate::change::read_old(&path),
    };
    let ledger = state::target_dir(state_dir, &target.state_key).join(crate::evidence::LEDGER_FILE);
    crate::change::plan(&old, bytes, fp, head, &ledger, &target.root)
}

/// `fde ratify --delegated --verdict VERDICT [TARGET]`: ratify the registered
/// spec on the strength of a verifier's verdict, for a target whose config
/// delegates ratification (see [`crate::delegate`]).
///
/// Everything is checked before anything is written; any miss is a refusal
/// (`Violation`, exit 1; an unobservable fact is `Undetermined`, exit 2) and
/// writes NOTHING. Conditions: config `delegated-reversible`; the target is
/// registered; the state dir is outside the target; the target is a linked
/// git worktree; the verdict file lives outside the target, parses and
/// validates ([`delegate::validate_verdict`]); the registered spec parses and
/// has no `blocking = true` assumption; HEAD and dirty are observable.
///
/// Writes `ratify-verdict.json` (a byte-identical copy) and then
/// `ratification.json` (schema 2 plus the delegation record), both atomically;
/// when the second write fails the copy is removed again.
#[track_caller]
pub fn ratify_delegated(target: &ResolvedTarget, verdict: &Path, state_dir: &Path) -> Verdict {
    // Ruling S6: no config / no `ratify` key is delegated; `human` refuses; a
    // config that cannot be read as an answer is undetermined (never "missing").
    match delegate::read_config(state_dir, &target.state_key) {
        delegate::ConfigRead::Missing
        | delegate::ConfigRead::KeyAbsent
        | delegate::ConfigRead::Set(RatifyMode::DelegatedReversible) => {}
        delegate::ConfigRead::Set(RatifyMode::Human) => {
            return delegate::refuse(format!(
                "ratification of {} is not delegated: {} says `ratify = \"{}\"` (the human \
                 set it; remove the key to delegate)",
                target.root.display(),
                delegate::config_path(state_dir, &target.state_key).display(),
                delegate::MODE_HUMAN
            ));
        }
        delegate::ConfigRead::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "cannot tell whether {} may be ratified by delegation, so it stays human-only: \
                 {why}",
                target.root.display()
            ));
        }
    }
    // S6: a delegated ratification never replaces a current HUMAN one (the
    // human's ratification is not the model's to overwrite). A stale one, an
    // unratified target and a delegated one may be (re-)ratified; whether the
    // current ratification can be read at all is undetermined, so refused.
    match observe(target, state_dir) {
        Determination::Known(Observed::Ratified(spec)) if spec.delegated.is_none() => {
            return delegate::refuse(format!(
                "{} already has a current human ratification; a delegated ratification does \\
                 not replace it (the human re-ratifies, or the spec changes first)",
                target.root.display()
            ));
        }
        Determination::Known(_) => {}
        Determination::Undetermined(why) => return why.into_verdict(),
    }
    // R4: a target that can write outside the confinement by configuration
    // ([env] / [sandbox].outside_commands) needs a human's allow_delegated. A
    // configuration that cannot be read is a refusal, never "no such section".
    match crate::sandbox_cfg::load(state_dir, &target.state_key) {
        Ok(cfg) => {
            if let Err(r) = cfg.check_delegable() {
                return delegate::refuse(r.0);
            }
        }
        Err(r) => {
            return delegate::refuse(format!(
                "the target config cannot be read for the delegation check: {}",
                r.0
            ))
        }
    }
    let reg = match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => {
            return delegate::refuse(format!(
                "target {} is not registered (run `fde begin` first)",
                target.root.display()
            ))
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    match state_outside_target(target, state_dir) {
        Verdict::Clean(_) => {}
        other => return other,
    }
    match delegate::is_linked_worktree(&target.root) {
        Determination::Known(true) => {}
        Determination::Known(false) => {
            return delegate::refuse(format!(
                "target {} is not a linked git worktree (`.git` is a directory): delegated \
                 ratification is only for a reversible, disposable worktree",
                target.root.display()
            ))
        }
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "cannot confirm that target {} is a linked git worktree: {}",
                target.root.display(),
                why.as_str()
            ))
        }
    }
    let verdict_path = match verdict.canonicalize() {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return delegate::refuse(format!("verdict file {} does not exist", verdict.display()))
        }
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot resolve verdict file {}: {e}",
                verdict.display()
            ))
        }
    };
    if verdict_path.starts_with(&target.root) {
        return delegate::refuse(format!(
            "verdict file {} is inside the target {}; it must live outside it",
            verdict_path.display(),
            target.root.display()
        ));
    }
    let verdict_bytes = match std::fs::read(&verdict_path) {
        Ok(b) => b,
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot read verdict file {}: {e}",
                verdict_path.display()
            ))
        }
    };
    let doc = match delegate::parse_verdict(&verdict_bytes) {
        Ok(d) => d,
        Err(why) => return delegate::refuse(why),
    };
    if let Err(why) = delegate::validate_verdict(&doc) {
        return delegate::refuse(why);
    }
    let spec_bytes = match std::fs::read(&reg.spec) {
        Ok(b) => b,
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot read the registered spec {}: {e}",
                reg.spec.display()
            ))
        }
    };
    let assumptions = match delegate::read_assumptions(&reg.spec, &spec_bytes) {
        Determination::Known(a) => a,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let blocking: Vec<&str> = assumptions
        .iter()
        .filter(|a| a.blocking)
        .map(|a| a.statement.as_str())
        .collect();
    if !blocking.is_empty() {
        return delegate::refuse(format!(
            "the spec has {} blocking assumption(s) ({}): a delegated ratification cannot \
             proceed until each is resolved or the human decides",
            blocking.len(),
            blocking.join("; ")
        ));
    }
    let Ok(assumption_count) = u32::try_from(assumptions.len()) else {
        return Verdict::undetermined("the spec has an unrepresentable number of assumptions");
    };
    let head = match crate::git::head(&target.root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "cannot ratify {}: the target HEAD commit cannot be determined: {}",
                target.root.display(),
                why.as_str()
            ))
        }
    };
    let dirty = match crate::git::is_dirty(&target.root) {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "cannot ratify {}: whether the target work tree is dirty cannot be determined: {}",
                target.root.display(),
                why.as_str()
            ))
        }
    };
    let plan = change_plan(
        target,
        state_dir,
        &spec_bytes,
        &fingerprint(&spec_bytes),
        &head,
    );
    let rat = Ratification {
        schema: RATIFICATION_SCHEMA,
        spec: reg.spec,
        fingerprint: fingerprint(&spec_bytes),
        head: Some(head),
        dirty: Some(dirty),
        asked: None,
        requirements: plan.requirements.clone(),
        carried: plan.carried.clone(),
        change: plan.note.clone(),
        delegated: Some(Delegation {
            delegated: delegate::MODE_DELEGATED.to_string(),
            verifier: doc.verifier.clone(),
            author: doc.author.clone(),
            decision: doc.decision.clone(),
            rationale: doc.rationale.clone(),
            verdict_sha256: fingerprint(&verdict_bytes),
            assumption_count,
        }),
    };
    let dir = state::target_dir(state_dir, &target.state_key);
    // Unratify first: never leave an older ratification standing next to a
    // half-written new one.
    if let Determination::Undetermined(why) = state::remove_if_present(&dir.join(RATIFICATION_FILE))
    {
        return why.into_verdict();
    }
    let verdict_copy = dir.join(delegate::VERDICT_FILE);
    if let Determination::Undetermined(why) =
        state::write_bytes_atomic(&verdict_copy, &verdict_bytes)
    {
        return why.into_verdict();
    }
    match state::write_json_atomic(&dir.join(RATIFICATION_FILE), &rat) {
        Determination::Known(()) => {
            plan.announce(true);
            recorded()
        }
        Determination::Undetermined(why) => {
            let _ = std::fs::remove_file(&verdict_copy);
            why.into_verdict()
        }
    }
}

/// Observe the ratification state of `target` under `state_dir`.
///
/// * `Ratified` — registered, ratified, and the recorded fingerprint equals
///   the SHA-256 of the registered spec's current bytes.
/// * `Unratified` — not registered (reason says "not registered"), registered
///   but not ratified, ratified for a different spec path, or the spec bytes
///   changed since ratification.
/// * `Undetermined` — an unreadable or corrupt store, or (once a ratification
///   exists) an unreadable or missing spec.
#[track_caller]
pub fn status(target: &ResolvedTarget, state_dir: &Path) -> Determination<Status> {
    match observe(target, state_dir) {
        Determination::Known(Observed::Ratified(spec)) => Determination::known(Status::Ratified {
            fingerprint: spec.fingerprint,
            delegated: spec.delegated.map(|d| *d),
        }),
        Determination::Known(Observed::Unratified { reason }) => {
            Determination::known(Status::Unratified { reason })
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The ratified spec of a target, as read in one observation: the bytes
/// whose SHA-256 is `fingerprint` are exactly `bytes` (no second read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatifiedSpec {
    /// Canonical path of the registered (and ratified) spec.
    pub path: PathBuf,
    /// Lowercase hex SHA-256 of `bytes`, equal to the recorded ratification.
    pub fingerprint: String,
    /// The spec bytes that were read and fingerprinted.
    pub bytes: Vec<u8>,
    /// The target commit the ratification was taken at.
    pub provenance: Provenance,
    /// The delegation record of a delegated ratification, `None` for a human one.
    pub delegated: Option<Box<Delegation>>,
    /// RED records carried over from the previous ratification (spec
    /// fde-change); they count like current records for the requirements
    /// they name, and are checked against their own earlier ratified head.
    pub carried: Vec<crate::change::CarriedRec>,
    /// What changed against the previous ratification, when it was decided.
    pub change: Option<Box<crate::change::ChangeNote>>,
}

/// [`status`] with the ratified spec bytes attached, for callers (the
/// evidence ledger) that must interpret the very bytes that were checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observed {
    /// See [`Status::Ratified`].
    Ratified(RatifiedSpec),
    /// See [`Status::Unratified`].
    Unratified {
        /// Why the target is not ratified (for stderr).
        reason: String,
    },
}

/// Same answers as [`status`], carrying the ratified spec bytes and the
/// ratification's [`Provenance`] on `Ratified`. A legacy (schema-1)
/// ratification is `Ratified` with [`Provenance::Legacy`]; deciding what that
/// means for evidence is the caller's job.
#[track_caller]
pub fn observe(target: &ResolvedTarget, state_dir: &Path) -> Determination<Observed> {
    let reg = match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => {
            return Determination::known(Observed::Unratified {
                reason: format!("target {} is not registered", target.root.display()),
            })
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let (rat, provenance) = match read_ratification(target, state_dir) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => {
            return Determination::known(Observed::Unratified {
                reason: format!(
                    "target {} is registered with spec {} but not ratified",
                    target.root.display(),
                    reg.spec.display()
                ),
            })
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if rat.spec != reg.spec {
        return Determination::known(Observed::Unratified {
            reason: format!(
                "the ratification is for spec {}, but the registered spec is {}",
                rat.spec.display(),
                reg.spec.display()
            ),
        });
    }
    let bytes = match std::fs::read(&reg.spec) {
        Ok(b) => b,
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot read the ratified spec {}: {e}",
                reg.spec.display()
            ))
        }
    };
    let current = fingerprint(&bytes);
    if current != rat.fingerprint {
        return Determination::known(Observed::Unratified {
            reason: format!(
                "spec {} {SPEC_CHANGED} (fingerprint {} now {current})",
                reg.spec.display(),
                rat.fingerprint
            ),
        });
    }
    Determination::known(Observed::Ratified(RatifiedSpec {
        path: reg.spec,
        fingerprint: current,
        bytes,
        provenance,
        delegated: rat.delegated.map(Box::new),
        carried: rat.carried,
        change: rat.change.map(Box::new),
    }))
}

/// Whether the registration file of `target` has no ratification next to it
/// and no evidence: `Known(true)` only when both are determined (no
/// `ratification.json`; ledger `records` empty or the ledger absent;
/// `env-runs.json` `runs` empty or the file absent). `Known(false)` when
/// either exists; `Undetermined` when a file cannot be read or parsed.
fn unratified_without_evidence(state_dir: &Path, key: &str) -> Determination<bool> {
    let dir = state::target_dir(state_dir, key);
    match std::fs::symlink_metadata(dir.join(RATIFICATION_FILE)) {
        Ok(_) => return Determination::known(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Determination::undetermined(format!("cannot stat the ratification: {e}")),
    }
    without_evidence(state_dir, key)
}

/// `Known(true)` only when the ledger `records` and `env-runs.json` `runs`
/// are both empty or absent; `Known(false)` when either holds an entry;
/// `Undetermined` when a file cannot be read or parsed.
fn without_evidence(state_dir: &Path, key: &str) -> Determination<bool> {
    let dir = state::target_dir(state_dir, key);
    for (file, field) in [
        ("evidence.json", "records"),
        (crate::env_run::RUNS_FILE, "runs"),
    ] {
        let path = dir.join(file);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Determination::undetermined(format!("cannot read {}: {e}", path.display()))
            }
        };
        let list = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.get(field).and_then(|l| l.as_array().map(Vec::len)));
        match list {
            Some(0) => {}
            Some(_) => return Determination::known(false),
            None => {
                return Determination::undetermined(format!(
                    "{} is not the expected JSON (no `{field}` list)",
                    path.display()
                ))
            }
        }
    }
    Determination::known(true)
}

/// Whether the registration of `target` has expired (N12): unratified, zero
/// evidence, and `registered_at` more than [`UNRATIFIED_TTL`] in the past.
/// A missing / non-integer / future `registered_at` does not expire. Callers
/// treat everything but `Known(true)` as not expired (guarded).
#[track_caller]
pub fn is_expired(target: &ResolvedTarget, state_dir: &Path) -> Determination<bool> {
    let reg = match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => return Determination::known(false),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let at = match reg.registered_at {
        Some(a) => a,
        None => return Determination::known(false),
    };
    match unratified_without_evidence(state_dir, &target.state_key) {
        Determination::Known(true) => {}
        Determination::Known(false) => return Determination::known(false),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    let now = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs(),
        Err(e) => return Determination::undetermined(format!("clock before the epoch: {e}")),
    };
    Determination::known(now > at && now - at > UNRATIFIED_TTL.as_secs())
}

/// Whether `cwd` is in the same project as `from` (the `registered_from`
/// recorded at `fde begin`). User ruling 2026-12-12: worktrees of the same git
/// repo are the same project, so the test is repository identity (equal
/// canonical git common dir), not a path prefix; a `cwd` under `from` also
/// counts. Git unable to answer for either side (not a repo, git error) is
/// NOT the same project: the restrictive side, never an allow.
fn same_project(cwd: &Path, from: &Path) -> bool {
    if cwd.starts_with(from) {
        return true;
    }
    match (crate::git::common_dir(cwd), crate::git::common_dir(from)) {
        (Determination::Known(a), Determination::Known(b)) => a == b,
        _ => false,
    }
}

/// The answer of [`self_forget_allowed`] when determined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfForget {
    /// The model may run the plain forget.
    Allow,
    /// The call is from another project than the registering one.
    OtherProject,
    /// The registration has evidence and the documents are not delivered or
    /// the review entry is not recorded; the string is why.
    NotConfirmed(String),
}

/// Whether the model may run a plain `fde forget` on `target` from `cwd`
/// (canonical) (N12, extended 2026-12-12): `Known(true)` only when `cwd` is
/// in the same project as `registered_from` (inside it, or in any worktree of
/// the same git repo — equal canonical git common dir) or inside the target
/// root AND either the target
/// has zero evidence (ratified or not), or `fde deliver` wrote the documents and
/// the review entry is recorded ([`crate::postreview::forget_ready`]). `OtherProject` / `NotConfirmed(why)` = determined no; `Undetermined` (including a registration
/// lacking `registered_from` — always for zero evidence, from outside the
/// target root on the 済 route —, an unreadable state or an undetermined
/// report) is a deny for the caller, which names the Ask route.
#[track_caller]
pub fn self_forget_allowed(
    target: &ResolvedTarget,
    state_dir: &Path,
    cwd: &Path,
    session: Option<&str>,
) -> Determination<SelfForget> {
    let reg = match read_registration(target, state_dir) {
        Determination::Known(Some(r)) => r,
        Determination::Known(None) => {
            return Determination::undetermined("the target has no registration")
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let from = reg.registered_from.as_deref();
    let in_root = cwd.starts_with(&target.root);
    // User ruling 2026-12-11: ratification does not block a model forget; only
    // evidence does. User ruling 2026-12-12: evidence does not block it once
    // the documents are delivered and the review entry recorded.
    match without_evidence(state_dir, &target.state_key) {
        // Zero evidence: the registering project must be recorded.
        Determination::Known(true) => match from {
            Some(from) => Determination::known(if same_project(cwd, from) || in_root {
                SelfForget::Allow
            } else {
                SelfForget::OtherProject
            }),
            None => Determination::undetermined(
                "the registration records no registering project (registered_from)",
            ),
        },
        // Evidence: only the 済 route, and only from the same project; inside
        // the target root is determined without `registered_from`, outside it
        // a registration lacking `registered_from` cannot name its project.
        // Backlog S7 (2026-12-16): the session that owns the target (owner.json
        // `owner` == the payload's session_id; Unowned / corrupt / absent or
        // empty session_id is NOT the owner) is not bound to the project: a
        // subagent's cwd resets to the parent's project. It still needs the
        // 済 route below (`forget_ready`: delivered + review entry recorded).
        Determination::Known(false) => {
            let owner_session = match (session, crate::owner::read(state_dir, &target.state_key)) {
                (Some(sid), crate::owner::Owner::Owned(rec)) => !sid.is_empty() && rec.owner == sid,
                _ => false,
            };
            if !in_root && !owner_session {
                match from {
                    Some(from) if !same_project(cwd, from) => {
                        return Determination::known(SelfForget::OtherProject)
                    }
                    Some(_) => {}
                    None => {
                        return Determination::undetermined(
                            "the registration records no registering project (registered_from)",
                        )
                    }
                }
            }
            match crate::postreview::forget_ready(target, state_dir) {
                Determination::Known(None) => Determination::known(SelfForget::Allow),
                Determination::Known(Some(why)) => {
                    Determination::known(SelfForget::NotConfirmed(why))
                }
                Determination::Undetermined(why) => Determination::Undetermined(why),
            }
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}
