//! fde-t15 R1: a requirement's optional `kind = "guard"`.
//!
//! A regression guard is a requirement whose property already holds and that
//! only needs protecting from regressing; a PASS completes it (user ruling
//! 2026-12-14). `begin`, `evidence` (red|green|pass|verify), `report`,
//! `deliver` and `run next` all read the key through [`guards_of`], from the
//! ratified spec's bytes, so they cannot disagree about what a spec says.
//! The only valid value is the string `"guard"`; anything else is
//! `Undetermined`, never read as "a normal requirement".

use std::collections::BTreeSet;
use std::path::Path;

use harness_core::verdict::Determination;

/// The one valid value of `kind`.
pub(crate) const GUARD: &str = "guard";

/// The ids of the requirements declaring `kind = "guard"`. `Undetermined`
/// when the spec is not UTF-8 / TOML or a `kind` value is not `"guard"`.
pub(crate) fn guards_of(path: &Path, bytes: &[u8]) -> Determination<BTreeSet<String>> {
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
    let mut out = BTreeSet::new();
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
        let Some(k) = r.get("kind") else {
            continue;
        };
        match k.as_str() {
            Some(GUARD) => {
                out.insert(id.to_owned());
            }
            _ => {
                return Determination::undetermined(format!(
                    "spec {} requirement {id}: kind {k} is not supported (the only valid value is \"{GUARD}\"; omit the key for a normal requirement)",
                    path.display()
                ))
            }
        }
    }
    Determination::known(out)
}
