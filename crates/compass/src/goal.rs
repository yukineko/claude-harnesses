//! `.compass/goal.toml` is the canonical statement of the goal (user ruling
//! 2026-12-23); `.compass/charter.md` is generated from it.
//!
//! `compass goal render [--write]` and `compass goal check`. Exit codes:
//! 0 = done / in sync, 1 = no goal.toml to render from, out of sync, or a
//! refused write, 2 = cannot determine (unreadable or invalid goal.toml,
//! unreadable charter.md).

use std::collections::HashSet;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::charter::Charter;

/// Unknown keys are an error: a key that is silently not rendered would drop
/// information from the generated charter.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Goal {
    north_star: String,
    #[serde(default)]
    next_action: String,
    #[serde(default)]
    dod: Vec<Dod>,
    #[serde(default)]
    measuring_stick: MeasuringStick,
    #[serde(default)]
    current_gap: Vec<Entry>,
    #[serde(default)]
    parked: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dod {
    id: String,
    text: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeasuringStick {
    #[serde(default)]
    primary: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    text: String,
}

fn goal_path(root: &Path) -> PathBuf {
    root.join(".compass").join("goal.toml")
}

/// The goal.toml text; `Ok(None)` only when there is positively no such entry.
fn read_goal(root: &Path) -> Result<Option<String>, String> {
    let path = goal_path(root);
    let cannot = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(cannot(e)),
        Ok(_) => std::fs::read_to_string(&path).map(Some).map_err(cannot),
    }
}

/// A text that goes into a charter section must not start a section of its own.
fn check_body(what: &str, text: &str) -> Result<(), String> {
    if text.lines().any(|l| l.starts_with("## ")) {
        return Err(format!("{what} has a line starting with `## `"));
    }
    Ok(())
}

/// A text that goes into a bullet must be one non-empty line.
fn check_bullet(what: &str, text: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.trim().contains(['\n', '\r']) {
        return Err(format!("{what} must be one non-empty line"));
    }
    Ok(())
}

fn to_charter(goal: Goal) -> Result<Charter, String> {
    if goal.north_star.trim().is_empty() {
        return Err("north_star is empty".to_string());
    }
    check_body("north_star", &goal.north_star)?;
    check_body("next_action", &goal.next_action)?;
    check_body("measuring_stick.primary", &goal.measuring_stick.primary)?;

    let mut seen = HashSet::new();
    let mut definition_of_done = Vec::new();
    for d in &goal.dod {
        check_bullet("a dod id", &d.id)?;
        check_bullet(&format!("the text of dod {}", d.id), &d.text)?;
        if !seen.insert(d.id.trim()) {
            return Err(format!("duplicate dod id {}", d.id.trim()));
        }
        let (id, text) = (d.id.trim(), d.text.trim());
        // A text that opens with its own punctuation follows the id directly.
        let sep = if text.starts_with(['(', '（', ':', '：']) {
            ""
        } else {
            ": "
        };
        definition_of_done.push(format!("{id}{sep}{text}"));
    }

    let mut gaps = Vec::new();
    for g in &goal.current_gap {
        check_body("a current_gap text", &g.text)?;
        gaps.push(g.text.trim());
    }
    let mut parked = Vec::new();
    for p in &goal.parked {
        check_bullet("a parked text", &p.text)?;
        parked.push(p.text.trim().to_string());
    }

    Ok(Charter {
        north_star: goal.north_star.trim().to_string(),
        definition_of_done,
        measuring_stick: goal.measuring_stick.primary,
        current_gap: gaps.join("\n"),
        next_action: goal.next_action,
        parked,
    })
}

/// The charter.md bytes for `root`; `Ok(None)` when it has no goal.toml.
fn rendered(root: &Path) -> Result<Option<String>, String> {
    let Some(text) = read_goal(root)? else {
        return Ok(None);
    };
    let path = goal_path(root);
    let invalid = |why: String| format!("invalid {}: {why}", path.display());
    let goal: Goal = toml::from_str(&text).map_err(|e| invalid(e.to_string()))?;
    let charter = to_charter(goal).map_err(invalid)?;
    Ok(Some(charter.to_markdown()))
}

/// `compass goal render`. Returns the process exit code.
pub fn render(root: &Path, write: bool) -> i32 {
    let md = match rendered(root) {
        Ok(Some(md)) => md,
        Ok(None) => {
            eprintln!("compass goal: no {}", goal_path(root).display());
            return 1;
        }
        Err(why) => {
            eprintln!("compass goal: {why}");
            return 2;
        }
    };
    if !write {
        return match std::io::stdout().write_all(md.as_bytes()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("compass goal: cannot write to stdout: {e}");
                2
            }
        };
    }
    if let Err(why) = harness_core::primary_tree::refuse_if_primary(
        &root.join(".compass"),
        "compass goal render --write",
    ) {
        eprintln!("compass goal: {why}");
        return 1;
    }
    let path = Charter::project_path(root);
    match std::fs::write(&path, md) {
        Ok(()) => {
            println!("compass: wrote charter to {}", path.display());
            0
        }
        Err(e) => {
            eprintln!("compass goal: cannot write {}: {e}", path.display());
            2
        }
    }
}

/// `compass goal check`. Returns the process exit code.
pub fn check(root: &Path) -> i32 {
    let md = match rendered(root) {
        Ok(Some(md)) => md,
        // No canonical file: nothing for charter.md to disagree with.
        Ok(None) => return 0,
        Err(why) => {
            eprintln!("compass goal: {why}");
            return 2;
        }
    };
    let path = Charter::project_path(root);
    match std::fs::read(&path) {
        Ok(bytes) if bytes == md.as_bytes() => return 0,
        Ok(_) => eprintln!(
            "compass goal: {} differs from the render of goal.toml",
            path.display()
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            eprintln!("compass goal: {} is missing", path.display())
        }
        Err(e) => {
            eprintln!("compass goal: cannot read {}: {e}", path.display());
            return 2;
        }
    }
    eprintln!("  edit .compass/goal.toml, then run `compass goal render --write`");
    1
}
