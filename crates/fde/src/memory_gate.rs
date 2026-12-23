//! `fde memory-gate`: PreToolUse entry for `Write|Edit|MultiEdit` (spec
//! autonomy-enforce-1 R7). Rules of behaviour belong in code, not in memory.
//!
//! Judged files: `.md` files directly in
//! `<account home>/.claude/projects/<any>/memory/`, except `MEMORY.md`, after
//! resolving symlinks and `..` in the parent directory. Denied:
//!
//! * the content after the call has no readable frontmatter, or no `type` among
//!   `user` / `project` / `reference` (`type` is read at the top level of the
//!   frontmatter or under `metadata:`);
//! * an Edit / MultiEdit of a file that is already `type: feedback`.
//!
//! An Edit whose result cannot be determined (`old_string` absent or ambiguous,
//! file unreadable) is an allow. A payload that is not JSON or has no string
//! `tool_name`, and a panic, are denied: see [`crate::hint_gate`].
//!
//! Known gap: writes to memory through Bash are not judged.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::push_delegate;

/// The deny reason for the payload (`Ok(Some)`), allow (`Ok(None)`), or `Err`
/// when the payload cannot be judged (not JSON / no string `tool_name`): the
/// caller denies that (CLAUDE.md 3).
pub fn decide(payload: &str) -> Result<Option<String>, String> {
    let v: Value = serde_json::from_str(payload).map_err(|e| format!("not valid JSON: {e}"))?;
    let tool = v
        .get("tool_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "no string tool_name in the payload".to_string())?;
    Ok(judge_call(&v, tool))
}

fn judge_call(v: &Value, tool: &str) -> Option<String> {
    let input = v.get("tool_input")?;
    let raw = Path::new(input.get("file_path")?.as_str()?);
    let path = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        Path::new(v.get("cwd")?.as_str()?).join(raw)
    };
    let name = path.file_name()?.to_str()?;
    if !name.ends_with(".md") || name == "MEMORY.md" {
        return None;
    }
    let parent = normalize(path.parent()?)?;
    if !is_memory_dir(&parent, &push_delegate::grant_home()?) {
        return None;
    }
    let file = parent.join(name);
    match tool {
        "Write" => content_problem(input.get("content")?.as_str()?),
        "Edit" => edited(&file, std::slice::from_ref(input)),
        "MultiEdit" => edited(&file, input.get("edits")?.as_array()?),
        _ => None,
    }
}

/// Canonicalize the deepest existing ancestor of `dir` and apply the remaining
/// components (which name nothing yet) lexically.
fn normalize(dir: &Path) -> Option<PathBuf> {
    let mut rest: Vec<Component> = Vec::new();
    let mut head: Vec<Component> = dir.components().collect();
    loop {
        let prefix: PathBuf = head.iter().collect();
        if let Ok(mut base) = std::fs::canonicalize(&prefix) {
            for c in rest.iter().rev() {
                match c {
                    Component::ParentDir => {
                        base.pop();
                    }
                    Component::CurDir => {}
                    other => base.push(other),
                }
            }
            return Some(base);
        }
        rest.push(head.pop()?);
    }
}

/// Is `dir` `<home>/.claude/projects/<one component>/memory`?
fn is_memory_dir(dir: &Path, home: &Path) -> bool {
    let Some(projects) = normalize(&home.join(".claude").join("projects")) else {
        return false;
    };
    let Ok(tail) = dir.strip_prefix(&projects) else {
        return false;
    };
    let parts: Vec<OsString> = tail
        .components()
        .map(|c| c.as_os_str().to_os_string())
        .collect();
    matches!(parts.as_slice(), [_, m] if m == "memory")
}

/// Judge an Edit / MultiEdit: apply `edits` to the current file.
fn edited(file: &Path, edits: &[Value]) -> Option<String> {
    let current = match std::fs::metadata(file) {
        Ok(m) if m.is_file() => Some(std::fs::read_to_string(file).ok()?),
        Ok(_) => return None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    // `None` is the observed NotFound above (a read failure already returned):
    // a file that does not exist yet starts from empty text.
    let mut text = match &current {
        Some(body) => body.clone(),
        None => String::new(),
    };
    for e in edits {
        let old = e.get("old_string")?.as_str()?;
        let new = e.get("new_string")?.as_str()?;
        let all = e
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if old.is_empty() {
            // Creating a file: only an absent or empty one accepts this.
            if !text.is_empty() {
                return None;
            }
            text = new.to_string();
            continue;
        }
        match text.matches(old).count() {
            0 => return None,
            1 => text = text.replacen(old, new, 1),
            _ if all => text = text.replace(old, new),
            _ => return None,
        }
    }
    if let Some(before) = current {
        if types(&before).is_some_and(|t| t.iter().any(|t| t == "feedback")) {
            return Some(reason("このファイルは `type: feedback` です。"));
        }
    }
    content_problem(&text)
}

/// The `type` values of the frontmatter (top level or under `metadata:`), or
/// `None` when there is no closed frontmatter block.
fn types(content: &str) -> Option<Vec<String>> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = content.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut found = Vec::new();
    let mut in_metadata = false;
    for line in lines {
        if line.trim_end() == "---" {
            return Some(found);
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        if !indented {
            in_metadata = key == "metadata";
        }
        if key == "type" && (!indented || in_metadata) {
            let value = value.split(" #").next().unwrap_or("").trim();
            found.push(value.trim_matches(['"', '\'']).to_string());
        }
    }
    None
}

fn content_problem(content: &str) -> Option<String> {
    const NEED: &str = "必要なもの: `type: user|project|reference` の frontmatter。";
    let Some(found) = types(content) else {
        return Some(reason(&format!(
            "frontmatter が無いか解析できません。{NEED}"
        )));
    };
    if found.iter().any(|t| t == "feedback") {
        return Some(reason("`type: feedback` は書けません。"));
    }
    if found.is_empty()
        || found
            .iter()
            .any(|t| !["user", "project", "reference"].contains(&t.as_str()))
    {
        return Some(reason(&format!(
            "`type` が許可された値ではありません。{NEED}"
        )));
    }
    None
}

fn reason(what: &str) -> String {
    format!(
        "fde memory-gate: {what}振る舞いの規則は memory ではなくコードにする: \
         `fde pending add` か backlog に spec 化の項目を積み、hook / gate / バイナリで強制する。"
    )
}
