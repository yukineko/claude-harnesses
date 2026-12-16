//! fde-t15 R1: a requirement's optional `kind = "guard"`.
//!
//! A regression guard is a requirement whose property already holds and that
//! only needs protecting from regressing; a PASS completes it (user ruling
//! 2026-12-14). `begin`, `evidence` (red|green|pass|verify), `report`,
//! `deliver` and `run next` all read the key through [`guards_of`], from the
//! ratified spec's bytes, so they cannot disagree about what a spec says.
//! fde-t11 R1 adds `kind = "smoke"` (with an optional `timeout_secs`, integer
//! 1..=3600) through the same reader ([`kinds_of`]). The valid values are the
//! strings `"guard"` and `"smoke"`; anything else is `Undetermined`, never
//! read as "a normal requirement".

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use harness_core::verdict::Determination;

/// A regression guard.
pub(crate) const GUARD: &str = "guard";
/// A requirement whose CMD starts the thing and checks it (fde-t11).
pub(crate) const SMOKE: &str = "smoke";
/// The smoke time limit when `timeout_secs` is not written.
pub(crate) const DEFAULT_SMOKE_SECS: u64 = 120;

/// What the spec says about requirement kinds.
#[derive(Debug, Default, Clone)]
pub(crate) struct Kinds {
    /// Ids with `kind = "guard"`.
    pub guards: BTreeSet<String>,
    /// Ids with `kind = "smoke"` -> their time limit in seconds.
    pub smokes: BTreeMap<String, u64>,
    /// S9: guard id -> the declared override (`overridden_by` / `override_note`).
    /// Display only: it never changes whether a guard is complete.
    pub overrides: BTreeMap<String, Override>,
}

/// A guard's declaration that other requirements intentionally change its
/// behaviour (`overridden_by = ["R1"]`, `override_note = "..."`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Override {
    /// Ids of the requirements that change the guarded behaviour.
    pub by: Vec<String>,
    /// Why the guarded behaviour changes (non-empty).
    pub note: String,
}

/// The ids of the requirements declaring `kind = "guard"`. `Undetermined`
/// when the spec is not UTF-8 / TOML, a `kind` value is not `"guard"` or
/// `"smoke"`, or a `timeout_secs` is invalid.
pub(crate) fn guards_of(path: &Path, bytes: &[u8]) -> Determination<BTreeSet<String>> {
    match kinds_of(path, bytes) {
        Determination::Known(k) => Determination::known(k.guards),
        Determination::Undetermined(why) => Determination::undetermined(why.as_str().to_owned()),
    }
}

/// Guards and smokes (with `timeout_secs`) of the spec, read once.
pub(crate) fn kinds_of(path: &Path, bytes: &[u8]) -> Determination<Kinds> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Determination::undetermined(format!("spec {} is not UTF-8", path.display()));
    };
    let doc: toml::Value = match toml::from_str(text) {
        Ok(d) => d,
        Err(e) => {
            return Determination::undetermined(format!(
                "spec {} is not valid TOML: {e}",
                path.display()
            ))
        }
    };
    let mut out = Kinds::default();
    let reqs = match doc.get("requirement") {
        None => return Determination::known(out),
        Some(toml::Value::Array(a)) => a,
        Some(_) => {
            return Determination::undetermined(format!(
                "spec {} has a `requirement` that is not an array of tables",
                path.display()
            ))
        }
    };
    let all_ids: BTreeSet<&str> = reqs
        .iter()
        .filter_map(|r| r.get("id").and_then(toml::Value::as_str))
        .collect();
    for r in reqs {
        let id = r.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let kind = match r.get("kind") {
            None => None,
            Some(k) => match k.as_str() {
                Some(GUARD) => Some(GUARD),
                Some(SMOKE) => Some(SMOKE),
                _ => {
                    return Determination::undetermined(format!(
                        "spec {} requirement {id}: kind {k} is not supported (the valid values are \"{GUARD}\" and \"{SMOKE}\"; omit the key for a normal requirement)",
                        path.display()
                    ))
                }
            },
        };
        let timeout = match r.get("timeout_secs") {
            None => None,
            Some(toml::Value::Integer(n)) if (1..=3600).contains(n) => Some(*n as u64),
            Some(v) => {
                return Determination::undetermined(format!(
                    "spec {} requirement {id}: timeout_secs {v} must be an integer 1..=3600",
                    path.display()
                ))
            }
        };
        if timeout.is_some() && kind != Some(SMOKE) {
            return Determination::undetermined(format!(
                "spec {} requirement {id}: timeout_secs is only valid with kind = \"{SMOKE}\"",
                path.display()
            ));
        }
        match read_override(path, id, r, kind == Some(GUARD), &all_ids) {
            Ok(Some(o)) if kind == Some(GUARD) => {
                out.overrides.insert(id.to_owned(), o);
            }
            Ok(_) => {}
            Err(why) => return Determination::undetermined(why),
        }
        match kind {
            Some(GUARD) => {
                out.guards.insert(id.to_owned());
            }
            Some(_) => {
                out.smokes
                    .insert(id.to_owned(), timeout.unwrap_or(DEFAULT_SMOKE_SECS));
            }
            None => {}
        }
    }
    Determination::known(out)
}

/// S9: validate a requirement's `overridden_by` / `override_note`. `Ok(None)`
/// when neither key is written. Every doubt is an `Err`: a non-array or a
/// non-string element, an empty array, an unknown or self-referencing id, the
/// keys on a requirement that is not `kind = "guard"`, or a missing / empty /
/// non-string note (a note with no `overridden_by` is refused too, so no
/// declaration is silently ignored).
fn read_override(
    path: &Path,
    id: &str,
    r: &toml::Value,
    is_guard: bool,
    all_ids: &BTreeSet<&str>,
) -> Result<Option<Override>, String> {
    let (by, note) = (r.get("overridden_by"), r.get("override_note"));
    if by.is_none() && note.is_none() {
        return Ok(None);
    }
    let at = format!("spec {} requirement {id}", path.display());
    if !is_guard {
        return Err(format!(
            "{at}: overridden_by / override_note are only valid with kind = \"{GUARD}\""
        ));
    }
    let Some(by) = by else {
        return Err(format!(
            "{at}: override_note is written without overridden_by"
        ));
    };
    let Some(arr) = by.as_array() else {
        return Err(format!(
            "{at}: overridden_by {by} must be an array of requirement ids"
        ));
    };
    if arr.is_empty() {
        return Err(format!("{at}: overridden_by is empty"));
    }
    let mut ids = Vec::new();
    for v in arr {
        let Some(o) = v.as_str() else {
            return Err(format!("{at}: overridden_by element {v} is not a string"));
        };
        if o == id {
            return Err(format!("{at}: overridden_by refers to itself"));
        }
        if !all_ids.contains(o) {
            return Err(format!(
                "{at}: overridden_by refers to {o}, which is not in the spec"
            ));
        }
        ids.push(o.to_owned());
    }
    match note.and_then(toml::Value::as_str) {
        Some(n) if !n.trim().is_empty() => Ok(Some(Override {
            by: ids,
            note: n.to_owned(),
        })),
        _ => Err(format!(
            "{at}: overridden_by needs a non-empty string override_note"
        )),
    }
}
