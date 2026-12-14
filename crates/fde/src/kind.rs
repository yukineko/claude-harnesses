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
