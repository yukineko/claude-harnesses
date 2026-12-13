//! The S4 classification a memory file must carry (R3).
//!
//! Vocabulary (user ruling 2026-12-13 Q2, docs/GLOSSARY.md `memory
//! frontmatter`): under the frontmatter's `metadata:` key, either
//! `enforced_by` (one item or a list; each item `<kind> <target>` or
//! `<kind>:<target>`, kind in mechanism / backlog / doc) or
//! `status: superseded` with a non-empty `supersedes` list. `status`, when
//! present, is one of active / superseded / archived / handoff.
//!
//! This module judges SHAPE only. Whether the cited things exist is `exist.rs`.
//!
//! The frontmatter is read by a small line parser, not a YAML library, on
//! purpose: real memory files carry `description: Same-repo sessions: members
//! queue ...`, which is not valid YAML (an unquoted `: ` inside a plain
//! scalar) yet is what Claude Code writes and what must keep passing. The
//! parser accepts exactly: top-level `key: value` / `key:` lines, a `metadata:`
//! block of two-space-indented `key: value` lines, block lists (`- item`) and
//! single-line flow lists (`[a, b]`), optional single / double quotes, comments
//! and blank lines. Anything else (a tab indent, a line that is no `key:`, an
//! unclosed `[` or quote, a flow mapping `{`, a repeated key) is a parse
//! failure, which is a deny.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mechanism,
    Backlog,
    Doc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// Everything after the separator (a `doc` target keeps its `#fragment`).
    pub target: String,
}

#[derive(Debug, Default)]
pub struct Classification {
    pub items: Vec<Item>,
    pub supersedes: Vec<String>,
}

#[derive(Debug)]
pub struct Fail {
    pub rule: &'static str,
    pub msg: String,
}

fn fail(rule: &'static str, msg: impl Into<String>) -> Fail {
    Fail {
        rule,
        msg: msg.into(),
    }
}

const STATUSES: [&str; 4] = ["active", "superseded", "archived", "handoff"];
const PLACEHOLDERS: [&str; 7] = ["todo", "tbd", "none", "n/a", "unknown", "-", "?"];

/// The text between the first `---` line and the next `---` line.
fn frontmatter(content: &str) -> Result<Vec<&str>, Fail> {
    let mut lines = content.split('\n');
    match lines.next() {
        Some(first) if first.trim_end_matches('\r') == "---" => {}
        _ => {
            return Err(fail(
                "missing-enforced-by",
                "frontmatter がありません (先頭行が `---` ではない)",
            ))
        }
    }
    let mut body: Vec<&str> = Vec::new();
    for l in lines {
        let l = l.trim_end_matches('\r');
        if l == "---" {
            return Ok(body);
        }
        body.push(l);
    }
    Err(fail(
        "bad-frontmatter",
        "frontmatter の閉じ `---` がありません",
    ))
}

/// A value of the small frontmatter dialect.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
    Scalar(String),
    List(Vec<String>),
    /// `key:` with nothing under it.
    Empty,
}

#[derive(Debug, Default)]
struct Parsed {
    top: Vec<(String, Val)>,
    meta: Option<Vec<(String, Val)>>,
}

fn unquote(v: &str) -> Result<String, String> {
    let v = v.trim();
    for q in ['"', '\''] {
        if let Some(rest) = v.strip_prefix(q) {
            return match rest.strip_suffix(q) {
                Some(inner) => Ok(inner.to_string()),
                None => Err(format!("引用符が閉じていません: {v}")),
            };
        }
    }
    Ok(v.to_string())
}

fn flow_list(v: &str) -> Result<Vec<String>, String> {
    let Some(inner) = v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) else {
        return Err(format!("`[` が同じ行で閉じていません: {v}"));
    };
    let mut items: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in inner.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                cur.push(c);
            }
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, ',') => {
                items.push(std::mem::take(&mut cur));
            }
            (None, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err(format!("引用符が閉じていません: {v}"));
    }
    if !cur.trim().is_empty() || !items.is_empty() {
        items.push(cur);
    }
    items.iter().map(|i| unquote(i)).collect()
}

fn value_of(raw: &str) -> Result<Val, String> {
    let v = raw.trim();
    if v.is_empty() {
        return Ok(Val::Empty);
    }
    if v.starts_with('[') {
        return flow_list(v).map(Val::List);
    }
    if v.starts_with('{') {
        return Err(format!("flow mapping `{{` は解析対象外です: {v}"));
    }
    unquote(v).map(Val::Scalar)
}

/// `key:` or `key: value` -> (key, raw value), the colon being the first one
/// followed by a space or the end of the line.
fn split_key(s: &str) -> Option<(&str, &str)> {
    for (i, c) in s.char_indices() {
        if c == ':' {
            let after = &s[i + 1..];
            if after.is_empty() || after.starts_with(' ') {
                let key = &s[..i];
                let ok = !key.is_empty()
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
                return ok.then_some((key, after.trim()));
            }
        }
    }
    None
}

fn push_key(into: &mut Vec<(String, Val)>, key: &str, v: Val) -> Result<(), String> {
    if into.iter().any(|(k, _)| k == key) {
        return Err(format!("キー `{key}` が重複しています"));
    }
    into.push((key.to_string(), v));
    Ok(())
}

fn parse_lines(lines: &[&str]) -> Result<Parsed, String> {
    let mut p = Parsed::default();
    // Which top-level key the indented lines belong to.
    let mut in_meta = false;
    // The metadata child indent, fixed by its first child.
    let mut child_indent: Option<usize> = None;
    for (n, line) in lines.iter().enumerate() {
        let no = n + 2;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        let text = line.trim_start_matches(' ');
        if text.starts_with('\t') {
            return Err(format!("{no} 行目: tab インデントは使えません"));
        }
        if indent == 0 {
            let Some((key, raw)) = split_key(text) else {
                return Err(format!(
                    "{no} 行目: `key: value` 形式ではありません: {line}"
                ));
            };
            in_meta = key == "metadata";
            child_indent = None;
            let v = value_of(raw).map_err(|m| format!("{no} 行目: {m}"))?;
            if in_meta {
                if v != Val::Empty {
                    return Err(format!(
                        "{no} 行目: `metadata:` の値が mapping ではありません"
                    ));
                }
                if p.meta.is_some() {
                    return Err(format!("{no} 行目: キー `metadata` が重複しています"));
                }
                p.meta = Some(Vec::new());
            } else {
                push_key(&mut p.top, key, v).map_err(|m| format!("{no} 行目: {m}"))?;
            }
            continue;
        }
        if !in_meta {
            // Block list items / wrapped scalars of other top-level keys carry
            // nothing memgate reads.
            continue;
        }
        let Some(meta) = p.meta.as_mut() else {
            return Err(format!("{no} 行目: metadata の内部状態が不正です"));
        };
        if let Some(item) = text
            .strip_prefix("- ")
            .or_else(|| (text == "-").then_some(""))
        {
            // A list item belongs to the last child key, which must be open.
            let Some((_, last)) = meta.last_mut() else {
                return Err(format!("{no} 行目: リスト項目の親キーがありません"));
            };
            let item = unquote(item).map_err(|m| format!("{no} 行目: {m}"))?;
            match last {
                Val::Empty => *last = Val::List(vec![item]),
                Val::List(l) => l.push(item),
                Val::Scalar(_) => {
                    return Err(format!("{no} 行目: スカラー値の下にリスト項目があります"))
                }
            }
            continue;
        }
        let ci = *child_indent.get_or_insert(indent);
        if indent != ci {
            // A wrapped continuation of the previous child's scalar.
            if indent > ci && matches!(meta.last(), Some((_, Val::Scalar(_)))) {
                continue;
            }
            return Err(format!("{no} 行目: インデントが不揃いです: {line}"));
        }
        let Some((key, raw)) = split_key(text) else {
            return Err(format!(
                "{no} 行目: `key: value` 形式ではありません: {line}"
            ));
        };
        let v = value_of(raw).map_err(|m| format!("{no} 行目: {m}"))?;
        push_key(meta, key, v).map_err(|m| format!("{no} 行目: {m}"))?;
    }
    Ok(p)
}

fn parse_item(raw: &str) -> Result<Item, String> {
    let s = raw.trim();
    // The kind ends at the first whitespace or `:`, whichever comes first.
    let Some(sep) = s.find(|c: char| c.is_whitespace() || c == ':') else {
        return Err(format!(
            "`{s}` は `<kind> <target>` / `<kind>:<target>` 形式ではありません"
        ));
    };
    let kind_word = &s[..sep];
    // Only ONE separator is consumed (`mechanism::x` keeps `:x`); whitespace
    // around it is not part of the target.
    let rest = &s[sep..];
    let target = match rest.strip_prefix(':') {
        Some(after) => after.trim(),
        None => rest.trim(),
    };
    let kind = match kind_word {
        "mechanism" => Kind::Mechanism,
        "backlog" => Kind::Backlog,
        "doc" => Kind::Doc,
        other => {
            return Err(format!(
                "kind `{other}` は未知です (mechanism / backlog / doc のみ)"
            ))
        }
    };
    if target.is_empty() {
        return Err(format!("`{s}`: target が空です"));
    }
    let lowered = target.to_ascii_lowercase();
    if PLACEHOLDERS.contains(&lowered.as_str()) {
        return Err(format!("`{s}`: target `{target}` はプレースホルダです"));
    }
    match kind {
        Kind::Doc => {
            let path = target.split('#').next().unwrap_or("");
            if path.is_empty() {
                return Err(format!("`{s}`: doc の path が空です"));
            }
            if path.starts_with('/') || path.split('/').any(|c| c == "..") {
                return Err(format!(
                    "`{s}`: doc は repo 相対パスのみ (絶対パス・`..` は不可)"
                ));
            }
        }
        Kind::Backlog => {
            if target.len() < 8 || !target.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!(
                    "`{s}`: backlog id は 8 桁以上の 16 進でなければなりません"
                ));
            }
        }
        Kind::Mechanism => {
            let head = target.split_whitespace().next().unwrap_or("");
            if head.starts_with('/') || head.split('/').any(|c| c == "..") {
                return Err(format!(
                    "`{s}`: mechanism は repo 相対パスまたは hook 名のみ (絶対パス・`..` は不可)"
                ));
            }
        }
    }
    Ok(Item {
        kind,
        target: target.to_string(),
    })
}

fn as_items(v: &Val) -> Result<Vec<Item>, String> {
    let strs: Vec<&str> = match v {
        Val::Scalar(s) => vec![s.as_str()],
        Val::List(l) => l.iter().map(String::as_str).collect(),
        Val::Empty => return Err("enforced_by が空です".to_string()),
    };
    if strs.is_empty() {
        return Err("enforced_by が空のリストです".to_string());
    }
    strs.into_iter().map(parse_item).collect()
}

fn as_names(v: &Val) -> Result<Vec<String>, String> {
    let strs: Vec<&str> = match v {
        Val::Scalar(s) => vec![s.as_str()],
        Val::List(l) => l.iter().map(String::as_str).collect(),
        Val::Empty => Vec::new(),
    };
    let mut out = Vec::new();
    for s in strs {
        let t = s.trim();
        if t.is_empty() || t.contains('/') || t == "MEMORY" || t == "MEMORY.md" {
            return Err(format!("supersedes の名前 `{s}` が不正です"));
        }
        out.push(t.to_string());
    }
    Ok(out)
}

fn get<'a>(kv: &'a [(String, Val)], key: &str) -> Option<&'a Val> {
    kv.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Judge the post-write content of a (non-index) memory file.
pub fn classify(content: &str) -> Result<Classification, Fail> {
    let lines = frontmatter(content)?;
    let parsed = parse_lines(&lines).map_err(|e| {
        fail(
            "bad-frontmatter",
            format!("frontmatter を解析できません: {e}"),
        )
    })?;
    if get(&parsed.top, "enforced_by").is_some() {
        return Err(fail(
            "bad-classification",
            "`enforced_by` が metadata の外 (トップレベル) にあります。`metadata:` の内側に置いてください",
        ));
    }
    let Some(meta) = parsed.meta else {
        return Err(fail(
            "missing-enforced-by",
            "frontmatter に `metadata:` がありません",
        ));
    };
    let mut out = Classification::default();
    let mut superseded = false;
    if let Some(st) = get(&meta, "status") {
        match st {
            Val::Scalar(s) if STATUSES.contains(&s.as_str()) => superseded = s == "superseded",
            other => {
                return Err(fail(
                    "bad-classification",
                    format!(
                        "`status` は active / superseded / archived / handoff のいずれかでなければなりません: {other:?}"
                    ),
                ))
            }
        }
    }
    if let Some(v) = get(&meta, "supersedes") {
        out.supersedes = as_names(v).map_err(|m| fail("bad-classification", m))?;
    }
    if let Some(v) = get(&meta, "enforced_by") {
        out.items = as_items(v).map_err(|m| fail("bad-classification", m))?;
    }
    if superseded && out.supersedes.is_empty() {
        return Err(fail(
            "bad-classification",
            "`status: superseded` には空でない `supersedes` リストが必要です",
        ));
    }
    if out.items.is_empty() && !superseded {
        return Err(fail(
            "missing-enforced-by",
            "metadata に `enforced_by` も (`status: superseded` + `supersedes`) もありません",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(meta: &str) -> String {
        format!("---\nname: t\ndescription: d\nmetadata:\n  type: feedback\n{meta}---\nbody\n")
    }

    #[test]
    fn separators_split_at_the_earlier_of_space_and_colon() {
        let i = parse_item("mechanism:crates/a/src/b.rs:12").map(|i| i.target);
        assert_eq!(i, Ok("crates/a/src/b.rs:12".to_string()));
        let i = parse_item("mechanism:modelguard gate").map(|i| i.target);
        assert_eq!(i, Ok("modelguard gate".to_string()));
        let i = parse_item("doc docs/x.md#f").map(|i| i.target);
        assert_eq!(i, Ok("docs/x.md#f".to_string()));
    }

    #[test]
    fn single_and_list_forms() {
        assert!(classify(&doc("  enforced_by: doc docs/x.md\n")).is_ok());
        assert!(classify(&doc(
            "  enforced_by:\n    - doc:docs/x.md\n    - backlog:cf02732d\n"
        ))
        .is_ok());
        assert!(classify(&doc(
            "  enforced_by: [doc docs/x.md, \"backlog:cf02732d\"]\n"
        ))
        .is_ok());
        assert!(classify(&doc("  enforced_by: []\n")).is_err());
        assert!(classify(&doc("")).is_err());
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let d = doc("  enforced_by: doc docs/x.md\n  enforced_by: doc docs/y.md\n");
        assert!(classify(&d).is_err());
    }

    #[test]
    fn colon_in_a_plain_description_is_tolerated() {
        let d = "---\nname: t\ndescription: Same-repo sessions: members queue\nmetadata:\n  type: feedback\n  enforced_by: doc docs/x.md\n---\nb\n";
        assert!(classify(d).is_ok());
    }

    #[test]
    fn unclosed_flow_and_flow_mapping_fail() {
        assert!(
            classify("---\nname: [unclosed\nmetadata:\n  enforced_by: doc docs/x.md\n---\n")
                .is_err()
        );
        assert!(classify("---\nname: t\nmetadata: {\n---\n").is_err());
    }
}
