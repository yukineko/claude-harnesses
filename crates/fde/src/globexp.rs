//! Expand a *safe relative glob* ([`crate::bashwords::WordPath::Glob`]) inside
//! the payload cwd, the way the shell would, so the gate can judge every path
//! the glob actually reaches (user ruling 2026-12-07: "only safe relative
//! globs pass").
//!
//! The pattern is relative, has no `..`, and no glob component starting with
//! `.`, so hidden entries are never matched (like the shell's default). It is
//! walked component by component from `cwd`; symlinks are followed (that is
//! the point: a link that reaches the target is found by the caller's
//! canonicalization of each match).
//!
//! Anything the walk cannot determine — a `read_dir` / `metadata` error other
//! than NotFound / NotADirectory, or more than [`MAX_MATCHES`] candidates — is
//! an `Err`, which the caller resolves to a deny. An `Ok` with no match is a
//! determined fact: the shell would pass the pattern through literally.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Upper bound on the paths kept while walking; beyond it the walk is
/// undetermined (deny), never silently truncated.
const MAX_MATCHES: usize = 20_000;

/// `ENOTDIR`: a path component is a file, not a directory.
const ENOTDIR: i32 = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Lit(char),
    Any,
    One,
    Class {
        neg: bool,
        ranges: Vec<(char, char)>,
    },
}

fn tokenize(comp: &str) -> Vec<Tok> {
    let cs: Vec<char> = comp.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            '\\' if i + 1 < cs.len() => {
                out.push(Tok::Lit(cs[i + 1]));
                i += 2;
            }
            '*' => {
                out.push(Tok::Any);
                i += 1;
            }
            '?' => {
                out.push(Tok::One);
                i += 1;
            }
            '[' => match parse_class(&cs, i) {
                Some((tok, next)) => {
                    out.push(tok);
                    i = next;
                }
                None => {
                    out.push(Tok::Lit('['));
                    i += 1;
                }
            },
            c => {
                out.push(Tok::Lit(c));
                i += 1;
            }
        }
    }
    out
}

/// Parse `[...]` starting at `cs[start] == '['`; `None` when unterminated
/// (the `[` is then a literal, as in the shell).
fn parse_class(cs: &[char], start: usize) -> Option<(Tok, usize)> {
    let mut i = start + 1;
    let neg = matches!(cs.get(i), Some('!') | Some('^'));
    if neg {
        i += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    loop {
        let c = *cs.get(i)?;
        if c == ']' && !first {
            return Some((Tok::Class { neg, ranges }, i + 1));
        }
        first = false;
        let lo = if c == '\\' {
            i += 1;
            *cs.get(i)?
        } else {
            c
        };
        if cs.get(i + 1) == Some(&'-') && cs.get(i + 2).is_some_and(|&h| h != ']') {
            let hi = cs[i + 2];
            ranges.push((lo, hi));
            i += 3;
        } else {
            ranges.push((lo, lo));
            i += 1;
        }
    }
}

fn is_glob(toks: &[Tok]) -> bool {
    toks.iter().any(|t| !matches!(t, Tok::Lit(_)))
}

fn matches_name(toks: &[Tok], name: &[char]) -> bool {
    match toks.split_first() {
        None => name.is_empty(),
        Some((Tok::Any, rest)) => (0..=name.len()).any(|k| matches_name(rest, &name[k..])),
        Some((tok, rest)) => match name.split_first() {
            None => false,
            Some((&c, tail)) => {
                let ok = match tok {
                    Tok::Lit(l) => *l == c,
                    Tok::One => true,
                    Tok::Class { neg, ranges } => {
                        ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi) != *neg
                    }
                    Tok::Any => false,
                };
                ok && matches_name(rest, tail)
            }
        },
    }
}

/// Text of a literal component (escapes removed).
fn literal_text(toks: &[Tok]) -> String {
    toks.iter()
        .map(|t| match t {
            Tok::Lit(c) => *c,
            _ => '?',
        })
        .collect()
}

/// The pattern with escapes removed: the path the shell passes through when
/// nothing matches.
pub fn unescape(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|c| literal_text(&tokenize_literal(c)))
        .collect::<Vec<_>>()
        .join("/")
}

fn tokenize_literal(comp: &str) -> Vec<Tok> {
    let cs: Vec<char> = comp.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '\\' && i + 1 < cs.len() {
            i += 1;
        }
        out.push(Tok::Lit(cs[i]));
        i += 1;
    }
    out
}

/// Expand `pattern` (relative, `/`-separated) in `cwd`. Returns the matches
/// as paths relative to `cwd`.
pub fn expand(cwd: &Path, pattern: &str) -> Result<Vec<PathBuf>, String> {
    let mut states: Vec<PathBuf> = vec![PathBuf::new()];
    for comp in pattern.split('/').filter(|c| !c.is_empty() && *c != ".") {
        let toks = tokenize(comp);
        let mut next: Vec<PathBuf> = Vec::new();
        if !is_glob(&toks) {
            let lit = literal_text(&toks);
            for s in &states {
                next.push(s.join(&lit));
            }
        } else {
            for s in &states {
                list_matches(cwd, s, &toks, &mut next)?;
                if next.len() > MAX_MATCHES {
                    return Err(format!(
                        "the glob `{pattern}` has more than {MAX_MATCHES} candidates"
                    ));
                }
            }
        }
        states = next;
        if states.is_empty() {
            return Ok(states);
        }
    }
    let mut found = Vec::new();
    for s in states {
        match fs::symlink_metadata(cwd.join(&s)) {
            Ok(_) => found.push(s),
            Err(e) if e.kind() == ErrorKind::NotFound || e.raw_os_error() == Some(ENOTDIR) => {}
            Err(e) => {
                return Err(format!(
                    "cannot stat the glob match {}: {e}",
                    cwd.join(&s).display()
                ))
            }
        }
    }
    Ok(found)
}

fn list_matches(
    cwd: &Path,
    dir: &Path,
    toks: &[Tok],
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let full = cwd.join(dir);
    let entries = match fs::read_dir(&full) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound || e.raw_os_error() == Some(ENOTDIR) => {
            return Ok(())
        }
        Err(e) => {
            return Err(format!(
                "cannot list {} to expand a glob: {e}",
                full.display()
            ))
        }
    };
    let dot_ok = matches!(toks.first(), Some(Tok::Lit('.')));
    for entry in entries {
        let entry = entry.map_err(|e| {
            format!(
                "cannot read an entry of {} to expand a glob: {e}",
                full.display()
            )
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && !dot_ok {
            continue;
        }
        let chars: Vec<char> = name.chars().collect();
        if matches_name(toks, &chars) {
            out.push(dir.join(entry.file_name()));
        }
    }
    Ok(())
}
