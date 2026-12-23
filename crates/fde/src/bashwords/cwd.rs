//! Working-directory tracking for the gate's Bash word check (backlog 738d2e91, review R33-1 /
//! R33-2). A child module of `bashwords`: it shares the lexer's private types.

use super::*;

// ---- backlog 738d2e91 (review R33-1 / R33-2): the working directory moves inside a command ----

/// A possible working directory of a simple command: the text a relative word is joined to
/// (relative to the hook cwd, or absolute; `""` is the hook cwd itself), or a directory the
/// gate cannot compute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cwd {
    Rel(String),
    Unknown,
}

pub(super) type CwdSet = Vec<Cwd>;

/// More possible directories than this collapse to {hook cwd, unknown}.
const MAX_CWD_SET: usize = 16;

/// What one simple command does to the working directory.
enum CdEffect {
    NotCd,
    /// `cd`/`pushd` to this literal (tilde-expanded) target.
    To(String),
    /// A directory change the gate cannot compute (`cd -`, `popd`, `cd $x`, `cd` with HOME
    /// unusable, a CDPATH lookup, an odd option).
    Opaque,
}

/// `base` + `rel` as a path text: an absolute `rel` wins, `.` keeps `base`.
fn join_cwd(base: &str, rel: &str) -> String {
    if rel.starts_with('/') || base.is_empty() {
        rel.to_string()
    } else if rel == "." {
        base.to_string()
    } else {
        format!("{base}/{rel}")
    }
}

fn is_command_word(w: &Word) -> bool {
    w.redir == Redir::None && !is_assign_shape(w) && !KEYWORDS.contains(&word_text(w).as_str())
}

/// The directory change simple command `ws` (the non-redirect words of one segment) makes.
fn cd_effect(ws: &[&Word], home: Option<&str>, cdpath: bool) -> CdEffect {
    let Some(mut ci) = ws.iter().position(|w| is_command_word(w)) else {
        return CdEffect::NotCd;
    };
    while matches!(word_text(ws[ci]).as_str(), "builtin" | "command") {
        ci += 1;
        while ws.get(ci).is_some_and(|w| word_text(w).starts_with('-')) {
            ci += 1;
        }
        if ci >= ws.len() {
            return CdEffect::NotCd;
        }
    }
    let name = word_text(ws[ci]);
    let is_pushd = match name.as_str() {
        "cd" => false,
        "pushd" => true,
        "popd" => return CdEffect::Opaque,
        _ => return CdEffect::NotCd,
    };
    let mut args = &ws[ci + 1..];
    while let Some(first) = args.first() {
        let t = word_text(first);
        let skip = if is_pushd {
            t == "--"
        } else {
            matches!(t.as_str(), "-L" | "-P" | "-e" | "-@" | "--")
        };
        if !skip {
            break;
        }
        args = &args[1..];
    }
    let Some(arg) = args.first() else {
        return match home {
            Some(h) if !h.is_empty() && !is_pushd => CdEffect::To(h.to_string()),
            _ => CdEffect::Opaque,
        };
    };
    let text = word_text(arg);
    if text.starts_with('-') || (is_pushd && text.starts_with('+')) || arg.glob {
        return CdEffect::Opaque;
    }
    let path = if arg.expansion.is_some() {
        let rest = text
            .strip_prefix("${HOME}")
            .or_else(|| text.strip_prefix("$HOME"));
        match (rest, home) {
            (Some(r), Some(h))
                if !h.is_empty()
                    && (r.is_empty() || r.starts_with('/'))
                    && !r.contains(['$', '`', '{', '*', '?', '[']) =>
            {
                format!("{h}{r}")
            }
            _ => return CdEffect::Opaque,
        }
    } else {
        match expand_tilde(&arg.chars, home) {
            Ok(p) if !p.is_empty() => p,
            _ => return CdEffect::Opaque,
        }
    };
    let dotted = path == "."
        || path == ".."
        || path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with('/');
    if cdpath && !dotted {
        return CdEffect::Opaque;
    }
    CdEffect::To(path)
}

/// The possible working directories of every simple command (segment). Monotone: a `cd` may
/// fail, so the directory before it stays possible; every directory a `cd` can reach from a
/// possible one is added. A command with a group / subshell / substitution / loop / function
/// (the lexer cannot scope a `cd` there, and a loop body or function can run before the
/// `cd` text) applies every directory to every segment.
pub(super) fn cwd_sets(
    words: &[Word],
    command: &str,
    home: Option<&str>,
) -> std::collections::BTreeMap<usize, CwdSet> {
    let mut by_seg: std::collections::BTreeMap<usize, Vec<&Word>> = Default::default();
    for w in words {
        by_seg.entry(w.seg).or_default().push(w);
    }
    // `HOME` / `CDPATH` assigned in the command change what `cd` / `~` mean.
    let assigns = |name: &str| {
        words.iter().any(|w| {
            let t = word_text(w);
            t.strip_prefix(name)
                .is_some_and(|r| r.starts_with('=') || r.starts_with("+="))
                || (t == name && !w.glob)
        })
    };
    let home = if assigns("HOME") { None } else { home };
    let cdpath = assigns("CDPATH") || std::env::var_os("CDPATH").is_some_and(|v| !v.is_empty());
    let structured = command.contains(['(', ')', '{', '}', '`'])
        || words
            .iter()
            .any(|w| COMPOUND_KEYWORDS.contains(&word_text(w).as_str()));
    let mut cur: CwdSet = vec![Cwd::Rel(String::new())];
    let mut sets = std::collections::BTreeMap::new();
    for (seg, ws) in &by_seg {
        sets.insert(*seg, cur.clone());
        let plain: Vec<&Word> = ws
            .iter()
            .copied()
            .filter(|w| w.redir == Redir::None)
            .collect();
        let reach: Vec<Cwd> = match cd_effect(&plain, home, cdpath) {
            CdEffect::NotCd => continue,
            CdEffect::Opaque => vec![Cwd::Unknown],
            CdEffect::To(t) => cur
                .iter()
                .map(|c| match c {
                    Cwd::Rel(p) => Cwd::Rel(join_cwd(p, &t)),
                    Cwd::Unknown => Cwd::Unknown,
                })
                .collect(),
        };
        for c in reach {
            if !cur.contains(&c) {
                cur.push(c);
            }
        }
        if cur.len() > MAX_CWD_SET {
            cur = vec![Cwd::Unknown, Cwd::Rel(String::new())];
        }
    }
    if structured {
        for v in sets.values_mut() {
            *v = cur.clone();
        }
    }
    sets
}

/// `wp` as it reads when the command runs in directory `p` instead of the hook cwd; `None`
/// when `p` does not change it.
fn path_under(p: &str, wp: &WordPath) -> Option<WordPath> {
    let join_prefix = |s: &str| -> String {
        if s.is_empty() || s.starts_with('/') {
            s.to_string()
        } else {
            join_cwd(p, s)
        }
    };
    match wp {
        WordPath::Literal { spelled, path } if !path.starts_with('/') => Some(WordPath::Literal {
            spelled: spelled.clone(),
            path: join_cwd(p, path),
        }),
        WordPath::Glob { spelled, pattern } if !pattern.starts_with('/') => {
            if p.starts_with('/')
                || p.contains(['*', '?', '[', '\\'])
                || p.split('/').any(|c| c == "..")
            {
                Some(opaque_deny(format!(
                    "the Bash glob `{spelled}` runs after a `cd` to `{p}`, which the fde gate \
                     cannot confine to the cwd subtree"
                )))
            } else {
                Some(WordPath::Glob {
                    spelled: spelled.clone(),
                    pattern: join_cwd(p, pattern),
                })
            }
        }
        WordPath::Unresolvable {
            why,
            kind: Unres::Other,
            prefixes,
            write,
        } => {
            let np: Vec<String> = prefixes.iter().map(|s| join_prefix(s)).collect();
            (np != *prefixes).then(|| WordPath::Unresolvable {
                why: why.clone(),
                kind: Unres::Other,
                prefixes: np,
                write: *write,
            })
        }
        _ => None,
    }
}

/// `paths` (the judgement of a child-shell payload run in segment `seg`) again for every other
/// directory the segment may run in.
pub(super) fn paths_in_other_cwds(paths: Vec<WordPath>, set: &[Cwd], out: &mut Vec<WordPath>) {
    for c in set {
        match c {
            Cwd::Rel(p) if p.is_empty() => {}
            Cwd::Rel(p) => out.extend(paths.iter().filter_map(|wp| path_under(p, wp))),
            Cwd::Unknown => {
                if !paths.is_empty() {
                    out.push(opaque_deny(
                        "a child shell runs after a `cd` the fde gate cannot compute, so it \
                         cannot tell which directory its relative paths are in"
                            .to_string(),
                    ));
                }
            }
        }
    }
}

/// The relative words of each segment again under every other possible directory of that
/// segment; under an unknown directory a relative word in a write position is denied.
pub(super) fn cwd_variant_words(
    words: &[Word],
    writes: &std::collections::HashMap<usize, bool>,
    sets: &std::collections::BTreeMap<usize, CwdSet>,
    home: Option<&str>,
    out: &mut Vec<WordPath>,
) {
    let mut cmd_word: std::collections::HashMap<usize, usize> = Default::default();
    for (i, w) in words.iter().enumerate() {
        if is_command_word(w) {
            cmd_word.entry(w.seg).or_insert(i);
        }
    }
    for (i, w) in words.iter().enumerate() {
        let Some(set) = sets.get(&w.seg) else {
            continue;
        };
        if w.glob && w.expansion.is_none() {
            continue; // a glob next to a `cd` is already a CwdGlob deny
        }
        let write = match w.redir {
            Redir::Out => true,
            Redir::In => false,
            Redir::None => writes.get(&w.seg).copied().unwrap_or(true),
        };
        let is_cmd = cmd_word.get(&w.seg) == Some(&i);
        let base = plain_word_paths(w, write, home);
        for c in set {
            match c {
                Cwd::Rel(p) if p.is_empty() => {}
                Cwd::Rel(_) if is_cmd => {}
                Cwd::Rel(p) => out.extend(base.iter().filter_map(|wp| path_under(p, wp))),
                Cwd::Unknown => {
                    let leads_abs = matches!(w.chars.first(), Some(&('/', _)))
                        || w.chars.first() == Some(&('~', false));
                    if write && !is_cmd && !leads_abs {
                        out.push(WordPath::Unresolvable {
                            why: format!(
                                "the Bash word `{}` is a relative path written after a `cd` \
                                 whose target the fde gate cannot compute, so it cannot tell \
                                 which directory it is in",
                                w.spelled
                            ),
                            kind: Unres::Other,
                            prefixes: vec![String::new()],
                            write: true,
                        });
                    }
                }
            }
        }
    }
}

/// R33-2: `PATH` assigned a value with a relative entry (`.`, empty, `./x`, `$x`) makes every
/// later bare command word run whatever a planted file of that name says.
pub(super) fn relative_path_entry(words: &[Word]) -> Option<String> {
    for w in words {
        let t = word_text(w);
        let Some(v) = t.strip_prefix("PATH+=").or_else(|| t.strip_prefix("PATH=")) else {
            continue;
        };
        let bad = v.split(':').any(|e| {
            !(e.starts_with('/')
                || e.starts_with("~/")
                || e.starts_with("$HOME/")
                || e.starts_with("${HOME}/")
                || e == "$PATH"
                || e == "${PATH}")
        });
        if bad {
            return Some(t);
        }
    }
    None
}
