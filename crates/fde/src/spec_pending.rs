//! `fde spec pending` (want 50234602): the requirements of the specs tracked in
//! `ROOT/docs/specs/fde/*/` that the traceability table (the format
//! [`crate::deliver`] writes) does not show as met. Both on-disk layouts are
//! read, see [`resolve`]. Anything that cannot be
//! read is an error, never an empty list.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Serialize;

const GREEN: &str = "合格";
/// `fde spec close`: a requirement implemented before fde tracked it, closed
/// with a recorded (not re-observed) historical RED; it completes any requirement.
pub(crate) const HISTORY_RED: &str = "合格(履歴RED)";
/// The result of a PASS; it completes a regression guard only.
const PASS: &str = "合格(失敗確認なし)";

#[derive(Serialize)]
pub(crate) struct Pending {
    spec: String,
    req: String,
    reason: &'static str,
}

impl Pending {
    pub(crate) fn spec(&self) -> &str {
        &self.spec
    }
    pub(crate) fn req(&self) -> &str {
        &self.req
    }
}

/// Every unmet requirement, by spec directory name. `Err` names the spec
/// directory (or path) that could not be judged; no partial list is returned.
pub(crate) fn pending(root: &Path) -> Result<Vec<Pending>, String> {
    if !root.is_dir() {
        return Err(format!("root {} is not a directory", root.display()));
    }
    let base = root.join("docs/specs/fde");
    let unreadable = |e: std::io::Error| format!("cannot read {}: {e}", base.display());
    match std::fs::symlink_metadata(&base) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
        Ok(_) => {}
    }
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(&base).map_err(unreadable)? {
        let path = entry.map_err(unreadable)?.path();
        let meta =
            std::fs::metadata(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if meta.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();

    let mut out = Vec::new();
    for dir in dirs {
        let Some(spec) = dir.file_name().and_then(|n| n.to_str()) else {
            return Err(format!("spec directory {} is not UTF-8", dir.display()));
        };
        let fail = |why: String| format!("spec {spec}: {why}");
        let Some(layout) = resolve(&dir, spec).map_err(fail)? else {
            continue;
        };
        let ids = requirement_ids(&layout.spec).map_err(fail)?;
        let (met, reason) = match std::fs::read_to_string(&layout.trace) {
            Ok(csv) => (
                met_ids(&csv).map_err(|why| fail(format!("{}: {why}", layout.trace_name)))?,
                "no_green",
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => (BTreeSet::new(), "no_trace"),
            Err(e) => return Err(fail(format!("cannot read {}: {e}", layout.trace_name))),
        };
        for req in ids {
            // `csv_cell` prefixes `'` to a cell that looks like a formula.
            if !met.contains(&req) && !met.contains(&format!("'{req}")) {
                out.push(Pending {
                    spec: spec.to_owned(),
                    req,
                    reason,
                });
            }
        }
    }
    Ok(out)
}

/// Where one spec directory keeps its spec and its traceability table.
pub(crate) struct Layout {
    pub(crate) spec: PathBuf,
    pub(crate) trace: PathBuf,
    trace_name: &'static str,
}

/// Locate the spec of `dir` (named `name`). Layouts on disk:
/// A = `spec.toml` + `traceability.csv`; B (specforge + `fde deliver`) =
/// `specs/<name>.toml` (specforge also writes `specs/fde-<name>.toml`) +
/// `deliver/traceability.csv` (one run wrote `delivery/`; both spellings are
/// read). `Ok(None)` only for a directory with no entries at all. Two spec
/// files present at once (or both trace spellings) are ambiguous -- they could
/// disagree -- and, like an unknown layout, are an error: undetermined is never
/// "nothing pending".
pub(crate) fn resolve(dir: &Path, name: &str) -> Result<Option<Layout>, String> {
    let found = |paths: Vec<PathBuf>| -> Result<Vec<PathBuf>, String> {
        let mut hit = Vec::new();
        for p in paths {
            match std::fs::metadata(&p) {
                Ok(m) if m.is_file() => hit.push(p),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(format!("cannot read {}: {e}", p.display())),
            }
        }
        Ok(hit)
    };
    let specs = found(vec![
        dir.join("spec.toml"),
        dir.join("specs").join(format!("{name}.toml")),
        dir.join("specs").join(format!("fde-{name}.toml")),
    ])?;
    let spec = match specs.as_slice() {
        [one] => one.clone(),
        [] => {
            let mut it = std::fs::read_dir(dir)
                .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
            return match it.next() {
                None => Ok(None),
                Some(Err(e)) => Err(format!("cannot read {}: {e}", dir.display())),
                Some(Ok(_)) => Err(format!(
                    "no spec in a known layout (spec.toml, specs/{name}.toml or specs/fde-{name}.toml)"
                )),
            };
        }
        _ => {
            let names: Vec<String> = specs.iter().map(|p| p.display().to_string()).collect();
            return Err(format!(
                "more than one spec file ({}); which one is the spec is ambiguous",
                names.join(", ")
            ));
        }
    };
    if spec.file_name().and_then(|n| n.to_str()) == Some("spec.toml") {
        return Ok(Some(Layout {
            spec,
            trace: dir.join("traceability.csv"),
            trace_name: "traceability.csv",
        }));
    }
    let traces = found(vec![
        dir.join("deliver").join("traceability.csv"),
        dir.join("delivery").join("traceability.csv"),
    ])?;
    match traces.as_slice() {
        [] => Ok(Some(Layout {
            spec,
            trace: dir.join("deliver").join("traceability.csv"),
            trace_name: "deliver/traceability.csv",
        })),
        [one] => Ok(Some(Layout {
            spec,
            trace: one.clone(),
            trace_name: "deliver*/traceability.csv",
        })),
        _ => Err("both deliver/traceability.csv and delivery/traceability.csv exist".to_owned()),
    }
}

/// The `[[requirement]]` ids in file order; a spec without any is an error,
/// since an empty list would read as "all met".
fn requirement_ids(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let doc: toml::Value =
        toml::from_str(&text).map_err(|e| format!("spec.toml is not valid TOML: {e}"))?;
    let list = match doc.get("requirement").and_then(|r| r.as_array()) {
        Some(l) if !l.is_empty() => l,
        _ => return Err("spec.toml has no [[requirement]]".to_owned()),
    };
    let mut ids: Vec<String> = Vec::new();
    for r in list {
        let id = match r.get("id").and_then(|v| v.as_str()) {
            Some(id) if !id.is_empty() => id,
            _ => return Err("a requirement in spec.toml has no string id".to_owned()),
        };
        if ids.iter().any(|i| i == id) {
            return Err(format!("requirement id {id:?} repeats in spec.toml"));
        }
        ids.push(id.to_owned());
    }
    Ok(ids)
}

/// The requirement ids some row of the traceability table completes.
fn met_ids(csv: &str) -> Result<BTreeSet<String>, String> {
    let mut rows = parse_csv(csv.strip_prefix('\u{feff}').unwrap_or(csv))?.into_iter();
    let Some(header) = rows.next() else {
        return Err("it is empty".to_owned());
    };
    let column = |name: &str| header.iter().position(|h| h == name);
    let (Some(id), Some(result)) = (column("要件ID"), column("結果")) else {
        return Err("the header lacks 要件ID or 結果".to_owned());
    };
    // Without a `kind` column no row is a guard.
    let kind = column("kind");
    let mut met = BTreeSet::new();
    for row in rows {
        if row.len() != header.len() {
            return Err(format!(
                "a row has {} cells, the header has {}",
                row.len(),
                header.len()
            ));
        }
        let cell = |i: usize| row.get(i).map(String::as_str);
        let guard = kind.and_then(cell) == Some("guard");
        if cell(result) == Some(GREEN)
            || cell(result) == Some(HISTORY_RED)
            || (guard && cell(result) == Some(PASS))
        {
            met.extend(cell(id).map(str::to_owned));
        }
    }
    Ok(met)
}

/// Rows of quoted cells (`"` doubled inside), ended by CRLF or LF.
pub(crate) fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut chars = text.chars().peekable();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    while chars.peek().is_some() {
        if chars.next() != Some('"') {
            return Err("a cell is not quoted".to_owned());
        }
        let mut cell = String::new();
        loop {
            match chars.next() {
                None => return Err("a quoted cell never ends".to_owned()),
                Some('"') => {
                    if chars.next_if_eq(&'"').is_none() {
                        break;
                    }
                    cell.push('"');
                }
                Some(c) => cell.push(c),
            }
        }
        row.push(cell);
        match chars.next() {
            Some(',') => {
                if chars.peek().is_none() {
                    return Err("the last row is cut off".to_owned());
                }
                continue;
            }
            None => {}
            Some('\n') => {}
            Some('\r') if chars.next() == Some('\n') => {}
            Some(_) => return Err("unexpected text after a quoted cell".to_owned()),
        }
        rows.push(std::mem::take(&mut row));
    }
    Ok(rows)
}
