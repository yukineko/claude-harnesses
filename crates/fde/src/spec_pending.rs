//! `fde spec pending` (want 50234602): the requirements of the specs tracked in
//! `ROOT/docs/specs/fde/*/` that the adjacent `traceability.csv` (the format
//! [`crate::deliver`] writes) does not show as met. Anything that cannot be
//! read is an error, never an empty list.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;

use serde::Serialize;

const GREEN: &str = "合格";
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
        let ids = requirement_ids(&dir.join("spec.toml")).map_err(fail)?;
        let (met, reason) = match std::fs::read_to_string(dir.join("traceability.csv")) {
            Ok(csv) => (
                met_ids(&csv).map_err(|why| fail(format!("traceability.csv: {why}")))?,
                "no_green",
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => (BTreeSet::new(), "no_trace"),
            Err(e) => return Err(fail(format!("cannot read traceability.csv: {e}"))),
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

/// The `[[requirement]]` ids in file order; a spec without any is an error,
/// since an empty list would read as "all met".
fn requirement_ids(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read spec.toml: {e}"))?;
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
        if cell(result) == Some(GREEN) || (guard && cell(result) == Some(PASS)) {
            met.extend(cell(id).map(str::to_owned));
        }
    }
    Ok(met)
}

/// Rows of quoted cells (`"` doubled inside), ended by CRLF or LF.
fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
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
