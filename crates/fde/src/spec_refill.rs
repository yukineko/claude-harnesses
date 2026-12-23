//! `fde spec refill` (backlog e2b034b4 / want 3b75c67d): loop step 3-1b, read-only.
//!
//! Order: open wants -> `none`; else every unmet requirement
//! ([`crate::spec_pending::pending`]) not yet proposed -> `want`; else every
//! `.compass/goal.toml` `[[dod]]` that no spec's top-level `dod = "<id>"`
//! names -> `spec`; else `none`. Anything unreadable is an error (exit 2 with
//! nothing printed), never an empty answer.
//!
//! Duplicate suppression: a requirement is "already proposed" when the text
//! (title + notes) of a `queued` want, or of a live backlog task tagged
//! `want:<ID>` (status not done/failed/cancelled), contains the token
//! `<spec>/<req>` -- not preceded or followed by `[A-Za-z0-9_.-]`, so `R1`
//! does not match `R10`. The proposed want title begins with that token.
//! `goal.toml` is read only when no requirement is unmet.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct WantFile {
    #[serde(default, rename = "want")]
    wants: Vec<Want>,
}

#[derive(Deserialize)]
struct Want {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    notes: String,
    status: Option<String>,
}

#[derive(Deserialize)]
struct TaskFile {
    #[serde(default, rename = "task")]
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Task {
    #[serde(default)]
    title: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    tags: Vec<String>,
}

/// The TOML at `path`; `Ok(None)` when it does not exist.
fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let cannot = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(cannot(e)),
        Ok(_) => {}
    }
    if !std::fs::metadata(path).map_err(cannot)?.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(cannot)?;
    toml::from_str(&text)
        .map(Some)
        .map_err(|e| format!("cannot parse {}: {e}", path.display()))
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// `token` occurs in `text` bounded on both sides by a non-id character.
fn has_token(text: &str, token: &str) -> bool {
    text.match_indices(token).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + token.len()..].chars().next();
        !before.is_some_and(is_id_char) && !after.is_some_and(is_id_char)
    })
}

/// The text of every want/task that already carries a proposed requirement.
fn proposed_texts(root: &Path, wants: &[Want]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = wants
        .iter()
        .filter(|w| w.status.as_deref() == Some("queued"))
        .map(|w| format!("{}\n{}", w.title, w.notes))
        .collect();
    if let Some(f) = read_toml::<TaskFile>(&root.join(".backlog").join("tasks.toml"))? {
        for t in f.tasks {
            let live = !matches!(t.status.as_str(), "done" | "failed" | "cancelled");
            if live && t.tags.iter().any(|g| g.starts_with("want:")) {
                out.push(format!("{}\n{}", t.title, t.notes));
            }
        }
    }
    Ok(out)
}

/// Per spec directory name: (top-level `dod`, requirement id -> statement).
fn spec_meta(root: &Path, spec: &str) -> Result<(Option<String>, toml::Value), String> {
    let dir = root.join("docs/specs/fde").join(spec);
    // An empty directory holds no spec (it declares no dod); every other
    // directory must resolve to a spec in a known layout.
    let Some(layout) =
        crate::spec_pending::resolve(&dir, spec).map_err(|e| format!("spec {spec}: {e}"))?
    else {
        return Ok((None, toml::Value::Table(toml::map::Map::new())));
    };
    let path = layout.spec;
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let doc: toml::Value =
        toml::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    let dod = match doc.get("dod") {
        None => None,
        Some(v) => match v.as_str() {
            Some(s) if !s.is_empty() => Some(s.to_owned()),
            _ => {
                return Err(format!(
                    "{}: `dod` is not a non-empty string",
                    path.display()
                ))
            }
        },
    };
    Ok((dod, doc))
}

fn statement(doc: &toml::Value, req: &str) -> String {
    doc.get("requirement")
        .and_then(|r| r.as_array())
        .and_then(|l| {
            l.iter()
                .find(|r| r.get("id").and_then(|v| v.as_str()) == Some(req))
        })
        .and_then(|r| r.get("statement"))
        .and_then(|s| s.as_str())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn none(reason: &str) -> Vec<Value> {
    vec![json!({"action": "none", "reason": reason})]
}

/// The output lines (JSON values), or the reason the answer is undetermined.
pub(crate) fn refill(root: &Path) -> Result<Vec<Value>, String> {
    let wants = read_toml::<WantFile>(&root.join(".backlog").join("wants.toml"))?
        .map(|f| f.wants)
        .unwrap_or_default();
    let mut open = false;
    for w in &wants {
        match w.status.as_deref() {
            Some("captured" | "specified" | "ready") => open = true,
            Some("queued" | "done" | "dropped") => {}
            other => return Err(format!("want {} has status {other:?}", w.id)),
        }
    }
    if open {
        return Ok(none("wants_nonempty"));
    }

    let unmet = crate::spec_pending::pending(root)?;
    if !unmet.is_empty() {
        let proposed = proposed_texts(root, &wants)?;
        let mut out = Vec::new();
        for p in unmet {
            let token = format!("{}/{}", p.spec(), p.req());
            if proposed.iter().any(|t| has_token(t, &token)) {
                continue;
            }
            let (dod, doc) = spec_meta(root, p.spec())?;
            out.push(json!({
                "action": "want",
                "spec": p.spec(),
                "req": p.req(),
                "dod": dod,
                "title": format!("{token}: {}", statement(&doc, p.req())),
            }));
        }
        return Ok(if out.is_empty() {
            none("already_proposed")
        } else {
            out
        });
    }

    let mut covered: BTreeSet<String> = BTreeSet::new();
    let base = root.join("docs/specs/fde");
    match std::fs::read_dir(&base) {
        Ok(rd) => {
            for e in rd {
                let e = e.map_err(|e| format!("cannot read {}: {e}", base.display()))?;
                if let Some(name) = e.file_name().to_str() {
                    if e.path().is_dir() {
                        covered.extend(spec_meta(root, name)?.0);
                    }
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {e}", base.display())),
    }

    let goal_path = root.join(".compass").join("goal.toml");
    let Some(goal) = read_toml::<toml::Value>(&goal_path)? else {
        return Ok(none("no_goal_toml"));
    };
    let mut out = Vec::new();
    if let Some(list) = goal.get("dod") {
        let list = list
            .as_array()
            .ok_or_else(|| format!("{}: `dod` is not an array", goal_path.display()))?;
        for d in list {
            let id = match d.get("id").and_then(|v| v.as_str()) {
                Some(id) if !id.is_empty() => id,
                _ => {
                    return Err(format!(
                        "{}: a [[dod]] has no string id",
                        goal_path.display()
                    ))
                }
            };
            if !covered.contains(id) {
                let text = d.get("text").and_then(|v| v.as_str()).unwrap_or_default();
                out.push(json!({"action": "spec", "dod": id, "text": text}));
            }
        }
    }
    Ok(if out.is_empty() {
        none("nothing_to_refill")
    } else {
        out
    })
}
