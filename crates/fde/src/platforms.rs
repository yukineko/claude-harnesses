//! fde-t21 R1: a requirement's optional `platforms = ["linux" | "macos", ...]`.
//!
//! `begin`, `evidence red|green|pass`, `report` and `verify` all read the key
//! through [`declared_of`], so they cannot disagree about what a spec says.
//! A malformed value (empty array, unknown OS, not an array of strings) is
//! `Undetermined`; it is never read as "no declaration".

use std::collections::BTreeMap;
use std::path::Path;

use harness_core::verdict::Determination;

/// Prefix of the refusal printed on stderr by `evidence` when the requirement
/// does not declare the current OS (classified as `env-mismatch`).
pub(crate) const PREFIX: &str = "fde: env-mismatch:";

/// The OSes a `platforms` entry may name.
const KNOWN: [&str; 2] = ["linux", "macos"];

/// The OS this binary runs on, `None` when it is neither linux nor macos (a
/// requirement that declares `platforms` is then not runnable here).
pub(crate) fn current_os() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some("linux")
    } else if cfg!(target_os = "macos") {
        Some("macos")
    } else {
        None
    }
}

/// Requirement id -> declared platforms, for the requirements that declare
/// them. `Undetermined` when the spec is not UTF-8 / TOML or a `platforms`
/// value is invalid.
pub(crate) fn declared_of(
    path: &Path,
    bytes: &[u8],
) -> Determination<BTreeMap<String, Vec<String>>> {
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
    let mut out = BTreeMap::new();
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
        let Some(p) = r.get("platforms") else {
            continue;
        };
        let bad = |why: &str| {
            Determination::undetermined(format!(
                "spec {} requirement {id}: platforms {why} (expected a non-empty array of \"linux\" / \"macos\")",
                path.display()
            ))
        };
        let Some(arr) = p.as_array() else {
            return bad("is not an array");
        };
        if arr.is_empty() {
            return bad("is empty");
        }
        let mut list: Vec<String> = Vec::new();
        for v in arr {
            match v.as_str() {
                Some(s) if KNOWN.contains(&s) => {
                    if !list.iter().any(|x| x == s) {
                        list.push(s.to_owned());
                    }
                }
                _ => return bad(&format!("has an unsupported entry {v}")),
            }
        }
        out.insert(id.to_owned(), list);
    }
    Determination::known(out)
}

/// Whether a requirement declaring `platforms` can run on `os`.
pub(crate) fn runnable_on(platforms: &[String], os: Option<&str>) -> bool {
    os.is_some_and(|o| platforms.iter().any(|p| p == o))
}

/// Requirement id -> declared platforms, for the requirements that declare
/// `platforms` not including this machine's OS.
pub(crate) fn foreign_here(
    path: &Path,
    bytes: &[u8],
) -> Determination<BTreeMap<String, Vec<String>>> {
    match declared_of(path, bytes) {
        Determination::Known(mut m) => {
            let os = current_os();
            m.retain(|_, p| !runnable_on(p, os));
            Determination::known(m)
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The `evidence red|green|pass` refusal text for `req`, or `None` when `req`
/// may run here. An unreadable declaration is a refusal too (restrictive).
pub(crate) fn refusal(req: &str, path: &Path, bytes: &[u8]) -> Option<String> {
    let os = current_os();
    match declared_of(path, bytes) {
        Determination::Known(m) => {
            let p = m.get(req)?;
            if runnable_on(p, os) {
                return None;
            }
            Some(format!(
                "{PREFIX} {req} declares platforms [{}], this machine is {}",
                p.join(", "),
                os.unwrap_or("neither linux nor macos")
            ))
        }
        Determination::Undetermined(why) => {
            Some(format!("{PREFIX} platforms cannot be determined: {why}"))
        }
    }
}

/// `not runnable here (environment): R1 (declared platforms: macos), ...`, or
/// `None` when no requirement is listed.
pub(crate) fn section_line(ids: &BTreeMap<String, Vec<String>>) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let items: Vec<String> = ids
        .iter()
        .map(|(id, p)| format!("{id} (declared platforms: {})", p.join(", ")))
        .collect();
    Some(format!(
        "not runnable here (environment): {}",
        items.join(", ")
    ))
}
