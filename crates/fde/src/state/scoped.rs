//! Per-(user, repo) placement of the per-target state (want dbf69054, user ruling 2026-12-23).
//!
//! A target's state directory is `<state>/<uid>/<repo-key>/targets/<worktree key>`
//! (`harness_core::scope::scoped_dir`), so the ratification stays per worktree while the
//! directory tree is split per (user, repo). The pre-scoping location
//! `<state>/targets/<worktree key>` is the *legacy* location.
//!
//! # Design decision (fail-closed, master 2026-12-23)
//!
//! The GATE must not become blind to targets of other repos. [`target_roots`] therefore
//! enumerates EVERY scope under the state dir (`<state>/*/*/targets/*`) PLUS the unmigrated
//! legacy `<state>/targets/*`, never only the cwd's scope: a write into repo A's target from a
//! session whose cwd is repo B is still judged (and denied when it would be). Per-repo
//! isolation applies to where a *known* target's files live (and so to per-repo `status` /
//! report UX), not to the gate's protection set. Any IO error while enumerating is
//! `Undetermined` (-> deny), never an empty set.
//!
//! # Where a key lives
//!
//! `target_dir` receives only a state key. [`resolve_dir`] answers, in order: a scope noted by
//! `target::resolve` in this process or found by scanning, but only when its `registration.json`
//! exists; else the legacy dir when it exists at all (unmigrated data -- including a lone
//! human-written `target.toml` -- is read in place, never read as "absent"); else the noted scope (a fresh registration); else a scanned
//! scope dir; else the legacy path (an unknown key yields an absent, never a guessed scope).
//!
//! # Migration
//!
//! [`migrate_legacy`] copies `<state>/targets/<key>` into the scoped dir of the repo the
//! stored registration's root belongs to, `registration.json` LAST (a half copy is never taken
//! for a registered target). The original is left in place; the marker file
//! `<state>/targets/MIGRATED-20261223` lists what moved. A root whose scope cannot be
//! determined is not migrated and stays legacy-only (still enumerated by the gate). Idempotent:
//! a key whose scoped registration exists is skipped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use harness_core::scope::{self, Scope};
use harness_core::verdict::Determination;

const REGISTRATION: &str = "registration.json";
const TARGETS: &str = "targets";
/// Marker file left directly under the legacy `<state>/targets/`.
pub const MIGRATION_MARKER: &str = "MIGRATED-20261223";

static NOTED: Mutex<Option<HashMap<String, Scope>>> = Mutex::new(None);

/// Remember the scope of the target `root` (called by `target::resolve`).
pub fn note_scope(state_key: &str, root: &Path) {
    if let Determination::Known(s) = scope::resolve(root) {
        let mut g = NOTED.lock().unwrap_or_else(|p| p.into_inner());
        g.get_or_insert_with(HashMap::new)
            .insert(state_key.to_string(), s);
    }
}

fn noted(state_dir: &Path, key: &str) -> Option<PathBuf> {
    let g = NOTED.lock().unwrap_or_else(|p| p.into_inner());
    let s = g.as_ref()?.get(key)?;
    Some(scope::scoped_dir(state_dir, s).join(TARGETS).join(key))
}

/// Every `<state>/<user>/<repo>/targets` directory. `Undetermined` on any listing error.
pub fn scope_target_roots(state_dir: &Path) -> Determination<Vec<PathBuf>> {
    let mut out = Vec::new();
    for user in match list_dirs(state_dir) {
        Determination::Known(v) => v,
        Determination::Undetermined(w) => return Determination::Undetermined(w),
    } {
        if user.file_name().and_then(|n| n.to_str()) == Some(TARGETS) {
            continue;
        }
        let repos = match list_dirs(&user) {
            Determination::Known(v) => v,
            Determination::Undetermined(w) => return Determination::Undetermined(w),
        };
        for repo in repos {
            let t = repo.join(TARGETS);
            match std::fs::metadata(&t) {
                Ok(m) if m.is_dir() => out.push(t),
                // A `targets` that is not a directory cannot be enumerated: not "no targets".
                Ok(_) => {
                    return Determination::undetermined(format!(
                        "{} exists but is not a directory",
                        t.display()
                    ))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Determination::undetermined(format!("cannot stat {}: {e}", t.display()))
                }
            }
        }
    }
    out.sort();
    Determination::known(out)
}

/// Sub-directories of `dir`; an absent `dir` is empty, any other failure `Undetermined`
/// (except a vanished exact atomic-writer temp entry, which is skipped).
fn list_dirs(dir: &Path) -> Determination<Vec<PathBuf>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Determination::known(Vec::new())
        }
        Err(e) => {
            return Determination::undetermined(format!("cannot list {}: {e}", dir.display()))
        }
    };
    let mut v = Vec::new();
    for ent in rd {
        let ent = match ent {
            Ok(e) => e,
            Err(e) => {
                return Determination::undetermined(format!("cannot list {}: {e}", dir.display()))
            }
        };
        match std::fs::metadata(ent.path()) {
            Ok(m) if m.is_dir() => v.push(ent.path()),
            Ok(_) => {}
            // A concurrent atomic writer's temp file renamed away between read_dir and
            // stat: a temp file is never a target dir. Only NotFound AND an exact
            // atomic-temp name is skipped; every other failure stays undetermined.
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && super::is_atomic_tmp_name(&ent.file_name()) => {}
            Err(e) => {
                return Determination::undetermined(format!(
                    "cannot stat {}: {e}",
                    ent.path().display()
                ))
            }
        }
    }
    v.sort();
    Determination::known(v)
}

/// Every directory that may hold target dirs: all scopes plus the legacy `<state>/targets`
/// (the gate's protection set; see the module doc). Legacy comes last so a scoped copy of a
/// key wins when the caller de-duplicates by key.
pub fn target_roots(state_dir: &Path) -> Determination<Vec<PathBuf>> {
    let mut v = match scope_target_roots(state_dir) {
        Determination::Known(v) => v,
        Determination::Undetermined(w) => return Determination::Undetermined(w),
    };
    v.push(state_dir.join(TARGETS));
    Determination::known(v)
}

fn scanned(roots: &[PathBuf], key: &str, need_reg: bool) -> Option<PathBuf> {
    roots
        .iter()
        .map(|r| r.join(key))
        .find(|d| !need_reg || d.join(REGISTRATION).is_file())
}

/// The directory for `key` (see the module doc, "Where a key lives").
pub fn resolve_dir(state_dir: &Path, key: &str) -> PathBuf {
    let legacy = state_dir.join(TARGETS).join(key);
    // A scan that cannot list reports why and answers the unscoped location: the protection
    // set (`target_roots`, used by the gate) is separately Undetermined and denies.
    let roots = match scope_target_roots(state_dir) {
        Determination::Known(v) => v,
        Determination::Undetermined(why) => {
            eprintln!(
                "fde: cannot scan the scoped state dirs ({}); using the unscoped location",
                why.as_str()
            );
            return legacy;
        }
    };
    let noted = noted(state_dir, key);
    if let Some(n) = &noted {
        if n.join(REGISTRATION).is_file() {
            return n.clone();
        }
    }
    if let Some(s) = scanned(&roots, key, true) {
        return s;
    }
    if legacy.is_dir() {
        return legacy;
    }
    if let Some(n) = noted {
        return n;
    }
    scanned(&roots, key, false).unwrap_or(legacy)
}

/// Copy `from` (flat files) into `to`, `registration.json` last.
fn copy_target(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    let mut reg = None;
    for ent in std::fs::read_dir(from)? {
        let ent = ent?;
        if !std::fs::metadata(ent.path())?.is_file() {
            continue;
        }
        if ent.file_name() == REGISTRATION {
            reg = Some(ent.path());
            continue;
        }
        copy_file_nofollow(&ent.path(), &to.join(ent.file_name()))?;
    }
    if let Some(r) = reg {
        copy_file_nofollow(&r, &to.join(REGISTRATION))?;
    }
    Ok(())
}

/// Copy one file through the exclusive no-follow temp helper: the bytes land in an unpredictable
/// `create_new` + `O_NOFOLLOW` temp and are renamed into place, so a symlink planted at the
/// destination (or at a fixed temp name) is replaced, never written through. Any failure
/// (including an undetermined write) is an `Err`, never success.
fn copy_file_nofollow(src: &Path, dst: &Path) -> std::io::Result<()> {
    let bytes = std::fs::read(src)?;
    match crate::state::write_bytes_atomic(dst, &bytes) {
        Determination::Known(()) => Ok(()),
        Determination::Undetermined(why) => Err(std::io::Error::other(why.to_string())),
    }
}

/// [`migrate_legacy`] for callers that must not fail because of it: a failed migration leaves
/// the legacy data readable in place (`resolve_dir`) and in the gate set (`target_roots`), so
/// nothing becomes invisible; the failure is reported on stderr, never dropped.
pub fn migrate_reporting(state_dir: &Path) {
    if let Determination::Undetermined(why) = migrate_legacy(state_dir) {
        eprintln!(
            "fde: legacy state migration not completed: {}",
            why.as_str()
        );
    }
}

/// Migrate unscoped `<state>/targets/<key>` into the scoped location (see the module doc).
/// `Known(keys)` = keys migrated by this call; `Undetermined` = a legacy target could not be
/// examined or copied (it stays readable in place; nothing is deleted).
pub fn migrate_legacy(state_dir: &Path) -> Determination<Vec<String>> {
    let legacy_root = state_dir.join(TARGETS);
    let dirs = match list_dirs(&legacy_root) {
        Determination::Known(v) => v,
        Determination::Undetermined(w) => return Determination::Undetermined(w),
    };
    let mut moved = Vec::new();
    let mut failures = Vec::new();
    for dir in dirs {
        let Some(key) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        let reg_path = dir.join(REGISTRATION);
        let root = match std::fs::read(&reg_path) {
            Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) {
                Ok(v) => v["root"].as_str().map(PathBuf::from),
                Err(_) => None,
            },
            Err(_) => None,
        };
        let Some(root) = root.filter(|r| r.is_absolute()) else {
            continue; // not migratable: stays legacy-only, still in the gate set
        };
        let Determination::Known(sc) = scope::resolve(&root) else {
            continue; // repo undeterminable (e.g. root gone): legacy-only
        };
        let to = scope::scoped_dir(state_dir, &sc).join(TARGETS).join(&key);
        if to.join(REGISTRATION).is_file() {
            continue;
        }
        match copy_target(&dir, &to) {
            Ok(()) => moved.push(key),
            Err(e) => failures.push(format!("{}: {e}", dir.display())),
        }
    }
    if !moved.is_empty() {
        let marker = legacy_root.join(MIGRATION_MARKER);
        let mut text = match std::fs::read_to_string(&marker) {
            Ok(t) => Some(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
            Err(e) => {
                failures.push(format!("marker {}: {e}", marker.display()));
                None
            }
        };
        if let Some(text) = text.as_mut() {
            for k in &moved {
                text.push_str(&format!("migrated {k}\n"));
            }
            if let Err(e) = std::fs::write(&marker, text.as_bytes()) {
                failures.push(format!("marker {}: {e}", marker.display()));
            }
        }
    }
    if failures.is_empty() {
        Determination::known(moved)
    } else {
        Determination::undetermined(format!(
            "legacy migration incomplete: {}",
            failures.join("; ")
        ))
    }
}
