//! cad33b1d R4 (ruling 2026-12-24): in a write-capable command segment, an
//! argument or here-string word that mixes literal characters with an expansion
//! is denied instead of being analysed; the reason tells the caller to write it
//! literally. Words that are wholly an expansion, words without `$` / backtick
//! (globs, braces), redirect targets and read-only segments are not concerned.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{command_index, Redir, Word};

/// Indices (into `words`) of the mixed argument / here-string words of the
/// write-capable segments. A segment with no verdict counts as write-capable.
pub(super) fn mixed_argument_words(
    words: &[Word],
    writes: &HashMap<usize, bool>,
) -> HashSet<usize> {
    let mut by_seg: BTreeMap<usize, Vec<(usize, &Word)>> = Default::default();
    for (i, w) in words.iter().enumerate() {
        if w.redir == Redir::None {
            by_seg.entry(w.seg).or_default().push((i, w));
        }
    }
    let mut args: Vec<usize> = Vec::new();
    for ws in by_seg.values() {
        let plain: Vec<&Word> = ws.iter().map(|&(_, w)| w).collect();
        if let Some(c) = command_index(&plain) {
            args.extend(ws.iter().skip(c + 1).map(|&(i, _)| i));
        }
    }
    args.extend(
        words
            .iter()
            .enumerate()
            .filter(|(_, w)| w.redir == Redir::In && w.lt == 3)
            .map(|(i, _)| i),
    );
    args.into_iter()
        .filter(|&i| {
            words
                .get(i)
                .is_some_and(|w| writes.get(&w.seg).copied().unwrap_or(true) && is_mixed(w))
        })
        .collect()
}

/// The deny reason of a mixed word.
pub(super) fn reason(spelled: &str) -> String {
    format!(
        "the Bash word `{spelled}` mixes literal characters with an expansion in a \
         write-capable command: 展開と文字が混ざった語は解析しないので deny。パスは文字で\
         (literal に) 書く (例: `$HOME/x` ではなく `/home/<user>/x`)"
    )
}

/// At least one expansion, and at least one character outside every expansion.
fn is_mixed(w: &Word) -> bool {
    let mut covered = 0;
    let mut expansions = 0usize;
    let mut outside = 0usize;
    for &start in &w.active {
        if start < covered {
            continue; // inside the previous expansion
        }
        outside += start - covered;
        covered = expansion_end(&w.chars, start);
        expansions += 1;
    }
    outside += w.chars.len().saturating_sub(covered);
    expansions > 0 && outside > 0
}

/// One past the last character of the expansion starting at `chars[start]`
/// (`$` or a backtick). An unterminated form takes the rest of the word.
fn expansion_end(chars: &[(char, bool)], start: usize) -> usize {
    let at = |i: usize| chars.get(i).map(|&(c, _)| c);
    if at(start) == Some('`') {
        return (start + 1..chars.len())
            .find(|&i| at(i) == Some('`'))
            .map_or(chars.len(), |i| i + 1);
    }
    match at(start + 1) {
        Some(open @ ('{' | '(')) => {
            let close = if open == '{' { '}' } else { ')' };
            let mut depth = 0usize;
            for i in start + 1..chars.len() {
                if at(i) == Some(open) {
                    depth += 1;
                } else if at(i) == Some(close) {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return i + 1;
                    }
                }
            }
            chars.len()
        }
        Some(c) if c.is_ascii_alphabetic() || c == '_' => (start + 1..chars.len())
            .find(|&i| !at(i).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(chars.len()),
        Some(c) if c.is_ascii_digit() || "?@#$!-*".contains(c) => start + 2,
        // A lone `$`: the unquoted `$(` the lexer split, or a trailing `$`.
        _ => start + 1,
    }
}
