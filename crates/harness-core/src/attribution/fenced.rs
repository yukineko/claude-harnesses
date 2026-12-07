//! Which statements of a FENCED command may write (0a2a8128).

use super::*;

/// The statements of a FENCED command (a `cd` in a non-flat command, whose
/// directory is not tracked) that may write, as their source text, with the
/// statements it can PROVE read-only left out. `None` = cannot tell, and the
/// caller keeps the whole command (the restrictive side).
///
/// Dropping a provably read-only statement is sound even where the directory
/// is not tracked: it writes nothing, so no path it names can be a write
/// target. What the untracked directory could still affect is the relative
/// paths of the KEPT statements, so a `cd` is dropped only when no kept
/// statement can run after it. Outside a loop or function that is "no kept
/// statement after it in the text"; inside a loop a later `cd` runs before
/// the next iteration's earlier statements, so a `cd` in an open loop is
/// always kept. A command this cannot follow (heredoc, function, `case`,
/// group, subshell, an unbalanced loop) is `None`.
pub(super) fn fenced_writing_texts<'a>(
    command: &'a str,
    stmts: &[Statement],
) -> Option<Vec<&'a str>> {
    const OPENERS: [&str; 3] = ["for", "while", "until"];
    const PREFIX: [&str; 7] = ["if", "then", "else", "elif", "do", "!", "time"];
    const UNFOLLOWABLE: [&str; 9] = [
        "function", "select", "case", "esac", "{", "}", "[[", "(", ")",
    ];
    if stmts.iter().any(|s| s.heredoc) {
        return None;
    }
    let unfollowable = stmts.iter().any(|s| {
        !s.opaque
            && s.stages.iter().any(|st| {
                st.words
                    .iter()
                    .any(|w| UNFOLLOWABLE.contains(&w.as_str()) || w.ends_with("()"))
            })
    });
    if unfollowable {
        return None;
    }
    // Loop depth in force at each statement (text-based, so a quoted `"done"`
    // never closes a loop: that can only over-estimate the depth).
    let mut depth = 0usize;
    let mut depths = Vec::with_capacity(stmts.len());
    for s in stmts {
        let mut toks = command[s.start..s.end]
            .split_whitespace()
            .skip_while(|t| PREFIX.contains(t));
        match toks.next() {
            Some(t) if OPENERS.contains(&t) => depth += 1,
            Some("done") => depth = depth.checked_sub(1)?,
            _ => {}
        }
        depths.push(depth);
    }
    if depth != 0 {
        return None;
    }
    let mut keep: Vec<bool> = stmts
        .iter()
        .map(|s| s.opaque || !s.stages.iter().all(read_only_stage))
        .collect();
    let mut later_kept = false;
    for (k, s) in stmts.iter().enumerate().rev() {
        let is_cd = s.stages.iter().any(|st| program(st) == Some("cd"));
        if is_cd && (later_kept || depths[k] > 0) {
            keep[k] = true;
        }
        later_kept |= keep[k];
    }
    Some(
        stmts
            .iter()
            .zip(keep)
            .filter(|(_, k)| *k)
            .map(|(s, _)| &command[s.start..s.end])
            .collect(),
    )
}
