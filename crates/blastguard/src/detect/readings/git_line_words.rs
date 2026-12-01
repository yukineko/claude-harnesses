//! Two line-level rewrites that let the git rules read what a command line
//! implies but does not spell (backlog badf720d round 1):
//!
//! * [`normalize_work_tree_options`] — `git --work-tree={a,b}` (brace: the LAST
//!   expansion wins) and `git --work-tree /et?` (glob in the separate value
//!   word, which the shell expands) are written as the one concrete
//!   `--work-tree=<value>` git runs with. Each `--work-tree` word is rewritten
//!   independently; none is ever dropped, so a line with two of them keeps
//!   both values in front of the git reading (which judges a repeated
//!   `--work-tree` as Undetermined, and every value that is present is seen).
//! * [`apply_same_line_config`] — `git config … alias.X V` /
//!   `core.worktree W` / `include.path F` written by an EARLIER statement of the
//!   same line is written in front of every later `git` as `-c alias.X=V` /
//!   `--work-tree=W`, so the existing command-line readings judge it. What
//!   cannot be reflected (a non-literal value, an include of a file this line
//!   did not write, a `git -C R config …` write) is reported as an Ask reason
//!   when a later git verb could depend on it.
//!
//! Both only add judgements: a rewrite that cannot be placed leaves the line
//! as written.

use super::super::fileops::write_targets::git_verb_is_builtin;
use super::super::protected_call::operand::expand_glob_path;
use super::super::rm::{expand_braces_in_word, BraceWord};
use super::super::segment::segment_spans;
use super::super::vars::{quote_aware_words, unquote_literal_value};
use super::super::{
    has_glob_meta, here_document_layout, normalized_command, split_segments_with_separators,
};

/// Byte ranges of the whitespace-separated tokens of `s`.
fn token_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    for t in s.split_whitespace() {
        let Some(rel) = s[pos..].find(t) else { break };
        let start = pos + rel;
        pos = start + t.len();
        out.push((start, pos));
    }
    out
}

/// Maps `f` over the executable segments of `cmd` (not here-document bodies),
/// keeping every separator and gap byte; `None` when the segments cannot be
/// mapped back onto the text or `f` changes nothing.
fn map_segments(cmd: &str, mut f: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let segs = split_segments_with_separators(cmd);
    let spans = segment_spans(cmd, &segs)?;
    let (is_body, unclosed) = here_document_layout(&segs);
    let mut out = String::with_capacity(cmd.len());
    let mut cursor = 0;
    let mut changed = false;
    for (idx, (seg, &(start, end))) in segs.iter().zip(spans.iter()).enumerate() {
        out.push_str(cmd.get(cursor..start)?);
        cursor = end;
        let skip = is_body.get(idx).copied().unwrap_or(true) || unclosed.is_some_and(|o| idx >= o);
        match (!skip).then(|| f(&seg.text)).flatten() {
            Some(new) => {
                out.push_str(&new);
                changed = true;
            }
            None => out.push_str(&seg.text),
        }
    }
    out.push_str(cmd.get(cursor..)?);
    changed.then_some(out)
}

/// `git --work-tree=…` / `git --work-tree …` with a brace or glob value, as
/// the one concrete `--work-tree=<value>` the shell hands git.
pub(super) fn normalize_work_tree_options(cmd: &str) -> String {
    if !cmd.contains("--work-tree") {
        return cmd.to_string();
    }
    map_segments(cmd, |seg| {
        if !seg.contains("--work-tree") {
            return None;
        }
        let toks = token_spans(seg);
        let mut out = String::with_capacity(seg.len());
        let mut cursor = 0;
        let mut changed = false;
        let mut i = 0;
        while i < toks.len() {
            let (s, e) = toks[i];
            let t = &seg[s..e];
            let mut replace: Option<(usize, String)> = None; // (last token index, text)
                                                             // Every `--work-tree` word is normalised on its own and kept: a
                                                             // second one is judged downstream (git.rs: "given twice" is
                                                             // Undetermined), so no earlier value is dropped unjudged.
            if let Some(v) = t.strip_prefix("--work-tree=") {
                if let BraceWord::Words(ws) = expand_braces_in_word(v) {
                    replace = ws.last().map(|w| (i, format!("--work-tree={w}")));
                }
            } else if t == "--work-tree" {
                if let Some(&(vs, ve)) = toks.get(i + 1) {
                    let mut v = seg[vs..ve].to_string();
                    if let BraceWord::Words(ws) = expand_braces_in_word(&v) {
                        // `--work-tree a b`: the value is the first word.
                        v = ws.first().cloned().unwrap_or(v);
                    }
                    if has_glob_meta(&v) {
                        if let Some(mut hits) = expand_glob_path(&v) {
                            hits.sort();
                            if let Some(first) = hits.first() {
                                v = first.clone();
                            }
                        }
                    }
                    if v != seg[vs..ve] {
                        replace = Some((i + 1, format!("--work-tree {v}")));
                        // The option word itself is part of the replacement.
                    }
                }
            }
            if let Some((last, text)) = replace {
                out.push_str(&seg[cursor..s]);
                out.push_str(&text);
                cursor = toks[last].1;
                changed = true;
                i = last;
            }
            i += 1;
        }
        changed.then(|| {
            out.push_str(&seg[cursor..]);
            out
        })
    })
    .unwrap_or_else(|| cmd.to_string())
}

/// What an earlier `git config` of the line sets.
#[derive(Default)]
struct Written {
    aliases: Vec<(String, String)>,
    worktree: Option<String>,
    /// `--file F alias.N V`: what this line wrote into other files.
    files: Vec<(String, Vec<(String, String)>)>,
    /// Why part of what was written cannot be reflected.
    unreflected: Vec<String>,
}

/// One `git config` statement: `(scope file, key, value)` when it sets a value.
fn config_write(words: &[String], git_at: usize) -> Option<(Option<String>, String, String, bool)> {
    let mut i = git_at + 1;
    let mut globals = false;
    while i < words.len() && words[i] != "config" {
        let w = words[i].as_str();
        if !w.starts_with('-') {
            return None;
        }
        globals = true;
        i += if matches!(w, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace") {
            2
        } else {
            1
        };
    }
    i += 1;
    let mut file = None;
    let mut rest: Vec<&str> = Vec::new();
    while i < words.len() {
        let w = words[i].as_str();
        if matches!(w, "--file" | "-f") {
            file = words.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if let Some(f) = w.strip_prefix("--file=") {
            file = Some(f.to_string());
        } else if !w.starts_with('-') {
            rest.push(w);
        }
        i += 1;
    }
    let key = rest.first()?.to_ascii_lowercase();
    let value = rest.get(1)?;
    Some((file, key, (*value).to_string(), globals))
}

/// The config an earlier statement wrote, written in front of every later git;
/// the second value is the reason an Ask is needed (a later git verb may
/// depend on config that could not be reflected).
pub(super) fn apply_same_line_config(cmd: &str) -> (String, Option<String>) {
    if !cmd.contains("config") || !cmd.contains("git") {
        return (cmd.to_string(), None);
    }
    let mut w = Written::default();
    let mut ask: Option<String> = None;
    let rewritten = map_segments(cmd, |seg| {
        let words = quote_aware_words(seg);
        let toks = token_spans(seg);
        let tokens: Vec<&str> = toks.iter().map(|&(s, e)| &seg[s..e]).collect();
        let git_tok = super::super::words::command_candidates(&tokens)
            .into_iter()
            .find(|&i| {
                tokens
                    .get(i)
                    .is_some_and(|t| normalized_command(t) == "git")
            })?;
        // Words in step with the whitespace tokens only when no quoted value
        // holds a blank; otherwise the quote-aware words are authoritative.
        let git_word = words
            .iter()
            .position(|x| normalized_command(x) == "git")
            .unwrap_or(git_tok);
        if let Some((file, key, value, globals)) = config_write(&words, git_word) {
            record(&mut w, file, &key, &value, globals);
            return None;
        }
        if w.aliases.is_empty() && w.worktree.is_none() && w.unreflected.is_empty() {
            return None;
        }
        // A later git: the verb decides whether an unreflected write matters.
        let sub = words
            .iter()
            .skip(git_word + 1)
            .scan(false, |skip_next, x| {
                let take = !*skip_next;
                *skip_next = matches!(
                    x.as_str(),
                    "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace"
                );
                Some((take, x))
            })
            .find(|(take, x)| *take && !x.starts_with('-'))
            .map(|(_, x)| normalized_command(x).to_string());
        if let Some(sub) = &sub {
            if !w.unreflected.is_empty() && !git_verb_is_builtin(sub) && ask.is_none() {
                ask = Some(format!(
                    "an earlier statement of this line changes git's config ({}), and `git {sub}` \
could be an alias it defines: blastguard cannot establish what runs, so it refuses to guess",
                    w.unreflected.join("; ")
                ));
            }
        }
        let mut add = String::new();
        for (n, v) in &w.aliases {
            add.push_str(&format!(" -c 'alias.{n}={v}'"));
        }
        if let Some(wt) = &w.worktree {
            add.push_str(&format!(" --work-tree={wt}"));
        }
        if add.is_empty() {
            return None;
        }
        let end = toks.get(git_tok)?.1;
        Some(format!("{}{add}{}", &seg[..end], &seg[end..]))
    });
    (rewritten.unwrap_or_else(|| cmd.to_string()), ask)
}

fn record(w: &mut Written, file: Option<String>, key: &str, value: &str, globals: bool) {
    let literal = |s: &str| unquote_literal_value(s).filter(|v| !v.contains(['$', '`', '\'']));
    let Some(name) = key.strip_prefix("alias.") else {
        if key == "include.path" || (key.starts_with("includeif.") && key.ends_with(".path")) {
            let Some(path) = literal(value) else {
                w.unreflected.push(format!("{key} is not a literal path"));
                return;
            };
            match w.files.iter().find(|(f, _)| *f == path) {
                Some((_, aliases)) => w.aliases.extend(aliases.iter().cloned()),
                None => w.unreflected.push(format!(
                    "{key} includes {path}, whose content this line does not set"
                )),
            }
        } else if key == "core.worktree" {
            match literal(value) {
                Some(v)
                    if (v.starts_with('/') || v.starts_with('~')) && !globals && file.is_none() =>
                {
                    w.worktree = Some(v)
                }
                _ => w.unreflected.push(
                    "core.worktree is not an absolute literal for this repository".to_string(),
                ),
            }
        }
        return;
    };
    let Some(v) = literal(value) else {
        w.unreflected
            .push(format!("alias.{name} is not a literal value"));
        return;
    };
    match file {
        Some(f) => {
            let f = unquote_literal_value(&f).unwrap_or(f);
            match w.files.iter_mut().find(|(n, _)| *n == f) {
                Some((_, a)) => a.push((name.to_string(), v)),
                None => w.files.push((f, vec![(name.to_string(), v)])),
            }
        }
        None => w.aliases.push((name.to_string(), v)),
    }
}
