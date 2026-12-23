//! Remaining-work rule (harness-stopwork). A final answer that opens a
//! "remaining work" section (a heading whose words come from
//! `remaining_work_terms` in `data/vocab.toml`) and lists items under it that
//! are not handed off is not a stopping point: the work is either done, filed
//! in backlog, or asked about.
//!
//! * Sections are found on the CLEANED text (fenced code, blockquotes, inline
//!   code and 「」/『』 removed, line-aligned with the raw text).
//! * An item is handed off only by a backtick-quoted 8-hex backlog id on the
//!   SAME RAW line (before inline code is stripped) that is `pending` in the
//!   backlog store the CLI would use for the payload cwd, or in the main
//!   working tree's store; an id naming a `captured` want in that store's
//!   `wants.toml` counts too (want 4078f893).
//! * Anything that cannot be determined (no cwd, unreadable / unparseable
//!   store, cwd outside a git repo) is `Undetermined` and the caller blocks.
//! * Known limitation: a message that lists work WITHOUT such a heading is not
//!   detected (structure detection, not a guarantee).
//!
//! The process cwd and `BACKLOG_*` variables are never read: the store is
//! located from the payload cwd and `harness_core::config::home()` only.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::detect::{is_list_item, is_none_fragment, snippet, strip_blocks};
use crate::vocab::Vocab;

/// What the rule found.
pub enum Outcome {
    /// No unhandled remaining-work item.
    Clean,
    /// Items that are not handed off, plus the cited ids that resolved nowhere.
    Pending {
        items: Vec<String>,
        unresolved: Vec<String>,
    },
    /// Could not tell (store / cwd / structure). `items` are the items concerned.
    Undetermined { why: String, items: Vec<String> },
}

/// Line-aligned `inline code` removal: removed spans keep their newlines.
/// An odd number of backticks is left alone (more text stays visible).
fn blank_inline_code(text: &str) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    if parts.len() % 2 == 0 {
        return text.to_string();
    }
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i % 2 == 0 {
            out.push_str(p);
        } else {
            out.extend(p.chars().filter(|c| *c == '\n'));
        }
    }
    out
}

/// Line-aligned 「」/『』 removal. `Err` on an unclosed opener.
fn blank_quotes(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '「' | '『' => depth += 1,
            '」' | '』' => depth = depth.saturating_sub(1),
            '\n' => out.push('\n'),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    if depth > 0 {
        return Err("unclosed 「」 quote (the rest of the answer is unreadable)".into());
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Hash(usize),
    Bold,
}

/// A heading line: `#`..`######`, or a line that is wholly **bold**.
fn heading(cleaned: &str) -> Option<(Kind, String)> {
    let t = cleaned.trim();
    if t.starts_with('#') {
        let level = t.chars().take_while(|c| *c == '#').count();
        return Some((Kind::Hash(level), t[level..].trim().to_string()));
    }
    if t.len() > 4 && t.starts_with("**") && t.ends_with("**") {
        let inner = &t[2..t.len() - 2];
        if !inner.contains("**") {
            return Some((Kind::Bold, inner.trim().to_string()));
        }
    }
    None
}

/// Does this heading text open a remaining-work section?
fn opens(text: &str, v: &Vocab) -> bool {
    let lower = text.to_lowercase();
    let hits: Vec<usize> = v
        .remaining_work_terms
        .iter()
        .filter_map(|t| {
            let t = t.to_lowercase();
            lower.find(&t).map(|p| p + t.len())
        })
        .collect();
    if hits.is_empty() {
        return false;
    }
    let done = v
        .done_qualifiers
        .iter()
        .any(|d| lower.contains(&d.to_lowercase()));
    let negated = v
        .negation_markers
        .iter()
        .any(|n| lower.contains(&n.to_lowercase()));
    if done && !negated {
        return false;
    }
    // "## <term>: <none>": the heading itself says nothing remains.
    !hits.iter().any(|end| is_none_fragment(&lower[*end..], v))
}

/// `|---|:---:|` style separator row: cells of 3+ dashes (optional colons),
/// separated by pipes, with at least one pipe so a bare `---` rule is not matched.
fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') {
        return false;
    }
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    if t.trim().is_empty() {
        return false;
    }
    t.split('|').all(|cell| {
        let c = cell.trim().trim_start_matches(':').trim_end_matches(':');
        c.len() >= 3 && c.chars().all(|ch| ch == '-')
    })
}

fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn strip_marker(line: &str) -> &str {
    let t = line.trim_start();
    for p in ["- ", "* ", "+ ", "・"] {
        if let Some(r) = t.strip_prefix(p) {
            return r;
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    let rest = &t[digits..];
    for p in [".", ")", "．"] {
        if let Some(r) = rest.strip_prefix(p) {
            return r;
        }
    }
    t
}

fn ends_with_lead(cleaned: &str) -> bool {
    let t = cleaned.trim_end_matches(|c: char| c.is_whitespace() || "*_".contains(c));
    t.ends_with('：') || t.ends_with(':')
}

/// Top-level items of one section: indexes into the line arrays. `Err` is not
/// possible here; an empty section yields the heading index itself so the
/// emptiness is reported as an item.
fn section_items(cleaned: &[&str], from: usize, end: usize, v: &Vocab) -> Vec<usize> {
    let mut items = Vec::new();
    let mut content = false;
    let mut parent_seen = false;
    for k in from..end {
        let c = cleaned[k];
        if c.trim().is_empty() || heading(c).is_some() {
            continue;
        }
        // Markdown table scaffolding (separator row, and the header row directly
        // above it) is not a work item; data rows are still judged below.
        let next_row = (k + 1..end).find(|j| !cleaned[*j].trim().is_empty());
        if is_table_separator(c)
            || (next_row == Some(k + 1) && is_table_separator(cleaned[k + 1]) && c.contains('|'))
        {
            content = true;
            continue;
        }
        let list = is_list_item(c);
        if indent_of(c) >= 2 && parent_seen {
            continue;
        }
        if list {
            parent_seen = true;
            if is_none_fragment(strip_marker(c), v) {
                content = true;
            } else {
                items.push(k);
            }
            continue;
        }
        let next = (k + 1..end).find(|j| !cleaned[*j].trim().is_empty());
        let is_lead = ends_with_lead(c)
            && next.is_some_and(|j| heading(cleaned[j]).is_none() && is_list_item(cleaned[j]));
        if is_lead {
            content = true;
            continue;
        }
        parent_seen = true;
        items.push(k);
    }
    if items.is_empty() && !content {
        items.push(usize::MAX);
    }
    items
}

/// 8-hex ids written inside backticks on a RAW line.
fn quoted_ids(raw: &str) -> Vec<String> {
    let parts: Vec<&str> = raw.split('`').collect();
    if parts.len() % 2 == 0 {
        return Vec::new();
    }
    parts
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, p)| *p)
        .filter(|p| p.len() == 8 && p.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_string)
        .collect()
}

// ------------------------------------------------------------------ stores

/// The pending ids of one backlog store file, or why it cannot be read.
type View = Result<HashSet<String>, String>;

fn read_pending(path: &Path) -> View {
    let mut ids = read_ids(path, &["pending"], false)?;
    // Want 4078f893: the same store's wants.toml names open (`captured`)
    // wants, which are an accepted home for remaining work too. A wants.toml
    // that is absent / unreadable / unparseable contributes NO ids (want ids
    // are then not accepted: restrictive) and never turns the task read into
    // an error: task-id resolution does not depend on it.
    if let Some(dir) = path.parent() {
        if let Ok(wants) = read_want_ids(&dir.join("wants.toml")) {
            ids.extend(wants);
        }
    }
    Ok(ids)
}

/// Ids of `[[want]]` entries whose status is `captured`.
fn read_want_ids(path: &Path) -> View {
    let txt = std::fs::read_to_string(path)
        .map_err(|e| format!("wants {} is unreadable: {e}", path.display()))?;
    let t: toml::Table = txt
        .parse()
        .map_err(|e| format!("wants {} is unparseable: {e}", path.display()))?;
    let mut out = HashSet::new();
    if let Some(toml::Value::Array(wants)) = t.get("want") {
        for w in wants {
            let id = w.get("id").and_then(toml::Value::as_str);
            let st = w.get("status").and_then(toml::Value::as_str);
            if let (Some(id), Some("captured")) = (id, st) {
                out.insert(id.to_string());
            }
        }
    }
    Ok(out)
}

/// The ids of `path`'s tasks whose status is in `statuses`. `missing_ok`: a
/// store file that does not exist is an empty store (only the open-item check
/// asks for this; the hand-off check keeps treating it as unreadable).
fn read_ids(path: &Path, statuses: &[&str], missing_ok: bool) -> View {
    let txt = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if missing_ok && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(HashSet::new())
        }
        Err(e) => {
            return Err(format!(
                "backlog store {} is unreadable: {e}",
                path.display()
            ))
        }
    };
    let t: toml::Table = txt
        .parse()
        .map_err(|e| format!("backlog store {} is unparseable: {e}", path.display()))?;
    let mut out = HashSet::new();
    if let Some(toml::Value::Array(tasks)) = t.get("task") {
        for task in tasks {
            let id = task.get("id").and_then(toml::Value::as_str);
            let st = task.get("status").and_then(toml::Value::as_str);
            if let (Some(id), Some(st)) = (id, st) {
                if statuses.contains(&st) {
                    out.insert(id.to_string());
                }
            }
        }
    }
    Ok(out)
}

/// Nearest ancestor (inclusive) holding a `.git` entry, as the backlog CLI does.
fn repo_root(start: &Path) -> Option<PathBuf> {
    let mut dir = start.to_path_buf();
    loop {
        if dir.join(".git").exists() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// The main working tree (toplevel of the git common dir) for `root`.
fn main_tree(root: &Path) -> Result<PathBuf, String> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Ok(root.to_path_buf());
    }
    let txt = std::fs::read_to_string(&dot)
        .map_err(|e| format!("{} is unreadable: {e}", dot.display()))?;
    let gitdir = txt
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .ok_or_else(|| format!("{} has no gitdir line", dot.display()))?;
    let gitdir = root.join(gitdir);
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(c) => gitdir.join(c.trim()),
        Err(_) => gitdir,
    };
    let common = common
        .canonicalize()
        .map_err(|e| format!("git common dir {} is unresolvable: {e}", common.display()))?;
    if common.file_name().is_some_and(|n| n == ".git") {
        common
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "git common dir has no parent".to_string())
    } else {
        Err(format!(
            "git common dir {} is a non-.git directory (main working tree unknown)",
            common.display()
        ))
    }
}

/// The store the backlog CLI would use (pinned `store_dir`, else the repo
/// root's `.backlog`), then the main working tree's store.
fn open_stores(cwd: Option<&Path>, read: &dyn Fn(&Path) -> View) -> Vec<View> {
    let Some(cwd) = cwd else {
        return vec![Err("the Stop payload has no cwd".to_string())];
    };
    let mut paths: Vec<Result<PathBuf, String>> = Vec::new();
    let cfg = harness_core::config::home()
        .join(".backlog")
        .join("config.toml");
    let pinned = match std::fs::read_to_string(&cfg) {
        Ok(txt) => match txt.parse::<toml::Table>() {
            Ok(t) => Ok(t
                .get("store_dir")
                .and_then(toml::Value::as_str)
                .map(harness_core::config::expand_tilde)),
            Err(e) => Err(format!("{} is unparseable: {e}", cfg.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} is unreadable: {e}", cfg.display())),
    };
    let root = repo_root(cwd);
    match pinned {
        Err(e) => paths.push(Err(e)),
        Ok(Some(dir)) => paths.push(Ok(dir.join("tasks.toml"))),
        Ok(None) => paths.push(match &root {
            Some(r) => Ok(r.join(".backlog").join("tasks.toml")),
            None => Err(format!("cwd {} is outside any git repo", cwd.display())),
        }),
    }
    paths.push(match &root {
        Some(r) => main_tree(r).map(|m| m.join(".backlog").join("tasks.toml")),
        None => Err(format!("cwd {} is outside any git repo", cwd.display())),
    });
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut views = Vec::new();
    for p in paths {
        match p {
            Ok(path) => {
                if !seen.contains(&path) {
                    views.push(read(&path));
                    seen.push(path);
                }
            }
            Err(e) => views.push(Err(e)),
        }
    }
    views
}

enum Handoff {
    Handed,
    Not(Vec<String>),
    Undetermined(String),
}

fn resolve(ids: &[String], views: &[View]) -> Handoff {
    if ids.iter().any(|id| {
        views
            .iter()
            .any(|v| v.as_ref().is_ok_and(|s| s.contains(id)))
    }) {
        return Handoff::Handed;
    }
    let errs: Vec<&str> = views
        .iter()
        .filter_map(|v| v.as_ref().err().map(String::as_str))
        .collect();
    if errs.is_empty() {
        Handoff::Not(ids.to_vec())
    } else {
        Handoff::Undetermined(errs.join("; "))
    }
}

// ------------------------------------------------------------------- judge

/// Judge `answer` (the final message). `cwd` is the PAYLOAD cwd.
pub fn judge(answer: &str, cwd: Option<&Path>, v: &Vocab) -> Outcome {
    let raw_text = match strip_blocks(answer) {
        Ok(t) => t,
        Err(why) => {
            return Outcome::Undetermined {
                why,
                items: Vec::new(),
            }
        }
    };
    let cleaned_text = match blank_quotes(&blank_inline_code(&raw_text)) {
        Ok(t) => t,
        Err(why) => {
            return Outcome::Undetermined {
                why,
                items: Vec::new(),
            }
        }
    };
    let raw: Vec<&str> = raw_text.lines().collect();
    let cleaned: Vec<&str> = cleaned_text.lines().collect();
    if raw.len() != cleaned.len() {
        return Outcome::Undetermined {
            why: "raw and cleaned text are misaligned".into(),
            items: Vec::new(),
        };
    }

    let mut flagged: Vec<usize> = Vec::new();
    let mut empty_sections: Vec<String> = Vec::new();
    for (i, line) in cleaned.iter().enumerate() {
        let Some((kind, text)) = heading(line) else {
            continue;
        };
        if !opens(&text, v) {
            continue;
        }
        let end = (i + 1..cleaned.len())
            .find(|j| match (heading(cleaned[*j]), kind) {
                (None, _) => false,
                (Some((Kind::Bold, _)), _) | (Some(_), Kind::Bold) => true,
                (Some((Kind::Hash(b), _)), Kind::Hash(a)) => b <= a,
            })
            .unwrap_or(cleaned.len());
        for k in section_items(&cleaned, i + 1, end, v) {
            if k == usize::MAX {
                empty_sections.push(snippet(line));
            } else if !flagged.contains(&k) {
                flagged.push(k);
            }
        }
    }
    if flagged.is_empty() && empty_sections.is_empty() {
        return Outcome::Clean;
    }

    let mut views: Option<Vec<View>> = None;
    let mut items: Vec<String> = empty_sections
        .iter()
        .map(|h| format!("{h} (empty section)"))
        .collect();
    let mut unresolved: Vec<String> = Vec::new();
    let mut undetermined: Vec<String> = Vec::new();
    let mut unhandled = !empty_sections.is_empty();
    for k in flagged {
        let ids = quoted_ids(raw[k]);
        let handoff = if ids.is_empty() {
            Handoff::Not(Vec::new())
        } else {
            let vs = views.get_or_insert_with(|| open_stores(cwd, &read_pending));
            resolve(&ids, vs)
        };
        match handoff {
            Handoff::Handed => {}
            Handoff::Not(u) => {
                unhandled = true;
                items.push(snippet(raw[k]));
                unresolved.extend(u);
            }
            Handoff::Undetermined(why) => {
                items.push(snippet(raw[k]));
                if !undetermined.contains(&why) {
                    undetermined.push(why);
                }
            }
        }
    }
    if unhandled {
        unresolved.sort();
        unresolved.dedup();
        return Outcome::Pending { items, unresolved };
    }
    if undetermined.is_empty() {
        return Outcome::Clean;
    }
    Outcome::Undetermined {
        why: undetermined.join("; "),
        items,
    }
}

// ------------------------------------------------------- terminal marker (A5)

/// Whether the project's backlog has open (`pending` / `claimed`) work.
pub enum OpenItems {
    Yes,
    No,
    /// Could not tell (no cwd, unparseable / unreadable store, cwd outside a
    /// git repo). The caller treats this like `Yes`.
    Undetermined(String),
}

/// Read the same stores the hand-off check reads. A store file that does not
/// exist is empty; any other failure is undetermined unless another store
/// already shows open work.
pub fn open_items(cwd: Option<&Path>) -> OpenItems {
    let views = open_stores(cwd, &|p: &Path| read_ids(p, &["pending", "claimed"], true));
    if views
        .iter()
        .any(|v| v.as_ref().is_ok_and(|s| !s.is_empty()))
    {
        return OpenItems::Yes;
    }
    let errs: Vec<&str> = views
        .iter()
        .filter_map(|v| v.as_ref().err().map(String::as_str))
        .collect();
    if errs.is_empty() {
        OpenItems::No
    } else {
        OpenItems::Undetermined(errs.join("; "))
    }
}

/// Split the terminal marker off `answer`: the last non-empty line, trimmed,
/// must equal one of `v.terminal_markers` exactly. Returns whether it did and
/// the text without that line (the other checks must not see the marker).
pub fn split_terminal_marker<'a>(answer: &'a str, v: &Vocab) -> (bool, &'a str) {
    let trimmed = answer.trim_end();
    let (head, last) = match trimmed.rfind('\n') {
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
        None => ("", trimmed),
    };
    if v.terminal_markers.iter().any(|m| m == last.trim()) {
        (true, head)
    } else {
        (false, answer)
    }
}
