//! The ONE entry for the quote removal every path judgement needs (backlog
//! 5c848034).
//!
//! A raw operand token keeps its shell quoting: `"/etc"/f`, `settings'.json'`,
//! `--work-tree="~/.claude"`. The shell removes the quotes before the command
//! sees the word, so a judgement that matches the raw token against a
//! system-directory list, a protected glob, a physical landing or a `-C`
//! directory judges a path nobody writes (`cp x "/etc"/f` was Allow while
//! `cp x /etc/f` is Deny). Removing the quotes at each caller was the recurring
//! gap: a new caller, a new spelling hole.
//!
//! The path judgements ([`super`], `git_moved_dir`) therefore call
//! [`plain`] FIRST and use its value for everything after. The removal is done
//! by the shell word parser ([`first_shell_word`]), once; a word that still
//! needs real expansion (`$`, backtick) is returned untouched so the callers'
//! own unresolvable-operand handling applies.

use std::borrow::Cow;

use crate::detect::words::first_shell_word;
use harness_core::verdict::Determination;

/// The operand with its shell quoting removed, or `None` when nothing changes
/// or the result still needs real expansion (`$`, backtick).
pub(super) fn unquoted_operand(word: &str) -> Option<String> {
    let plain = decode(word)?;
    if plain == word || plain.contains(['$', '`']) {
        return None;
    }
    Some(plain)
}

/// The shell word `word` decodes to (`$'..'` / `$".."` through the git argv
/// decoder, everything else through the shell word parser), or `None` when it
/// cannot be decoded to exactly one word.
fn decode(word: &str) -> Option<String> {
    if word.contains("$'") || word.contains("$\"") {
        return match crate::detect::git::stash_argv_words(word) {
            Determination::Known(mut words) if words.len() == 1 => words.pop(),
            _ => None,
        };
    }
    first_shell_word(word)
}

/// The decoded word, or the word itself when it cannot be decoded. Unlike
/// [`unquoted_operand`] it does not reject a result that still holds `$`.
pub(in crate::detect) fn decoded(word: &str) -> String {
    decode(word).unwrap_or_else(|| word.to_string())
}

/// [`unquoted_operand`], or the word itself when there is nothing to remove.
pub(in crate::detect) fn plain(word: &str) -> Cow<'_, str> {
    match unquoted_operand(word) {
        Some(p) => Cow::Owned(p),
        None => Cow::Borrowed(word),
    }
}

/// The directories an absolute `path` whose DIRECTORY components hold glob
/// metacharacters (`/et?/f`, `/[e]tc/f`) expands to, read from the real
/// filesystem (a directory listing per glob component, through
/// `harness_core::boundary`), each joined with the leaf as written.
///
/// `None` when nothing is established: the path is relative, a component
/// carries a backslash, a listing cannot be read, no directory matches, or the
/// expansion is larger than [`MAX_GLOB_EXPANSIONS`]. The caller never reads
/// `None` as "nothing there": it keeps whatever verdict it already had.
pub(in crate::detect) fn expand_dir_globs(path: &str) -> Option<Vec<String>> {
    expand_glob_path(path)
        .filter(|p| !p.is_empty())
        .or_else(|| expand_dir_components(path))
}

/// The existing entries an absolute glob `path` expands to (every component,
/// the leaf included, matched against the real filesystem). `None` when the
/// path is relative, carries a backslash, a listing cannot be read, or the
/// expansion exceeds [`MAX_GLOB_EXPANSIONS`].
pub(in crate::detect) fn expand_glob_path(path: &str) -> Option<Vec<String>> {
    use globset::GlobBuilder;
    use std::path::Path;
    if !path.starts_with('/') || path.contains('\\') {
        return None;
    }
    let comps: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
    let mut current = vec![String::new()];
    for (i, comp) in comps.iter().enumerate() {
        let leaf = i + 1 == comps.len();
        let glob = crate::detect::has_glob_meta(comp);
        if !glob && !leaf {
            current.iter_mut().for_each(|b| {
                b.push('/');
                b.push_str(comp);
            });
            continue;
        }
        let matcher = if glob {
            Some(
                GlobBuilder::new(comp)
                    .literal_separator(true)
                    .build()
                    .ok()?
                    .compile_matcher(),
            )
        } else {
            None
        };
        let mut next = Vec::new();
        for base in &current {
            let dir = if base.is_empty() { "/" } else { base.as_str() };
            let Determination::Known(entries) =
                harness_core::boundary::read_dir_entries(Path::new(dir))
            else {
                continue;
            };
            for entry in entries {
                let Some(name) = entry.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let hit = match &matcher {
                    Some(m) => m.is_match(name),
                    None => name == *comp,
                };
                if hit {
                    next.push(format!("{base}/{name}"));
                }
            }
        }
        if next.len() > MAX_GLOB_EXPANSIONS {
            return None;
        }
        current = next;
        if current.is_empty() {
            break;
        }
    }
    Some(current)
}

/// The directories of `path` with glob DIRECTORY components expanded against the
/// real filesystem, each joined with the leaf as written (the leaf need not
/// exist).
fn expand_dir_components(path: &str) -> Option<Vec<String>> {
    use globset::GlobBuilder;
    use std::path::Path;
    if !path.starts_with('/') || path.contains('\\') {
        return None;
    }
    let comps: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
    let (leaf, dirs) = comps.split_last()?;
    let mut current = vec![String::new()];
    for comp in dirs {
        let mut next = Vec::new();
        if crate::detect::has_glob_meta(comp) {
            let matcher = GlobBuilder::new(comp)
                .literal_separator(true)
                .build()
                .ok()?
                .compile_matcher();
            for base in &current {
                let dir = if base.is_empty() { "/" } else { base.as_str() };
                let Determination::Known(entries) =
                    harness_core::boundary::read_dir_entries(Path::new(dir))
                else {
                    return None;
                };
                for entry in entries {
                    let Some(name) = entry.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if matcher.is_match(name) {
                        next.push(format!("{base}/{name}"));
                    }
                }
            }
        } else {
            next.extend(current.iter().map(|base| format!("{base}/{comp}")));
        }
        if next.is_empty() || next.len() > MAX_GLOB_EXPANSIONS {
            return None;
        }
        current = next;
    }
    Some(
        current
            .iter()
            .map(|base| format!("{base}/{leaf}"))
            .collect(),
    )
}

/// Upper bound on the entries one glob expansion may produce.
const MAX_GLOB_EXPANSIONS: usize = 64;
