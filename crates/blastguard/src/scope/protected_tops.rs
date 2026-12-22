//! Trees whose TOP LEVEL must not be deleted (spec
//! `docs/specs/blastguard-rm-claude-winhome.md`): `$HOME/.claude` itself (or a
//! glob emptying it), the transcript root `$HOME/.claude/projects` itself
//! (spec `docs/specs/gate-block-to-issue.md` section A), and a Windows profile `/mnt/<drive>/Users/<name>` seen
//! from WSL — itself and its direct entries. Everything else, the other
//! direct entries of `.claude` included, is left to the other rules.
//!
//! This answers a question about DELETION only; it is deliberately not part of
//! [`SafeRoots::irreplaceable_home_asset`], which also judges writes.

use super::{normalize_abs, SafeRoots};

/// Stand-in for a home that cannot be determined, so `~/…` stays placeable.
const UNKNOWN_HOME: &str = "/\u{1}unknown-home";

/// Can the path component `pattern` (maybe a glob) name the entry `name`?
/// Errs towards yes: a brace group matches anything, a bracket class counts as
/// `?`. A leading wildcard does not match a dot name (the shell's default).
fn may_name(pattern: &str, name: &str) -> bool {
    if pattern.contains('{') || pattern.contains('$') || pattern.contains('`') {
        return true;
    }
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let mut p = Vec::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '[' {
            chars.by_ref().find(|&d| d == ']');
            p.push('?');
        } else {
            p.push(c);
        }
    }
    let n: Vec<char> = name.chars().collect();
    // reach[j]: the pattern read so far can match the first `j` chars of `n`.
    let mut reach = vec![false; n.len() + 1];
    reach[0] = true;
    for c in p {
        let mut next = vec![false; n.len() + 1];
        for j in 0..=n.len() {
            next[j] = match c {
                '*' => reach[j] || (j > 0 && next[j - 1]),
                '?' => j > 0 && reach[j - 1],
                _ => j > 0 && reach[j - 1] && n[j - 1] == c,
            };
        }
        reach = next;
    }
    reach[n.len()]
}

/// `/mnt`, a drive, its `Users`, a profile or a profile's direct entry (the
/// ancestors are included: deleting one deletes every profile under it).
fn in_windows_profile_top(comps: &[&str]) -> bool {
    let Some((first, rest)) = comps.split_first() else {
        return false;
    };
    if !may_name(first, "mnt") || comps.len() > 5 {
        return false;
    }
    let drive_ok = rest.first().is_none_or(|d| {
        d.contains(['*', '?', '[', '{']) || (d.len() == 1 && d.chars().all(char::is_alphabetic))
    });
    // Drive mounts are case-insensitive.
    let users_ok = rest
        .get(1)
        .is_none_or(|u| may_name(&u.to_ascii_lowercase(), "users"));
    drive_ok && users_ok
}

/// Does `pattern`, as a child of a directory, take all of its contents (`*`,
/// `.*`, `{*,.*}`)? An unexpanded `$…` / backtick may be empty or `*`, so it
/// counts too. A name or a partial glob (`*.jsonl`) does not.
fn takes_everything(pattern: &str) -> bool {
    pattern.contains(['$', '`'])
        || (pattern.contains('*') && pattern.chars().all(|c| "*?.{},[]!^".contains(c)))
}

/// Can `pattern`, as a child of `.claude`, take the session transcript root
/// `projects` (the evidence tree; user ruling p-43625be7, 2026-12-22)? Folded
/// to lower case like the transcript classifier (case-insensitive volumes).
fn takes_transcript_root(pattern: &str) -> bool {
    may_name(&pattern.to_ascii_lowercase(), "projects")
}

/// `<home>/.claude` itself, everything in it, or `<home>/.claude/projects`
/// itself (entries inside `projects` are not this function's question). With
/// no home, ANY `.claude` may be the user's.
fn in_claude_top(comps: &[&str], home: Option<&str>) -> bool {
    let claude_at = |i: usize| {
        comps.get(i).is_some_and(|c| may_name(c, ".claude"))
            && match &comps[i + 1..] {
                [] => true,
                [child] => takes_everything(child) || takes_transcript_root(child),
                _ => false,
            }
    };
    let Some(home) = home else {
        return (0..comps.len()).any(claude_at);
    };
    let home: Vec<&str> = home.split('/').filter(|c| !c.is_empty()).collect();
    comps.len() > home.len()
        && home.iter().zip(comps).all(|(h, c)| may_name(c, h))
        && claude_at(home.len())
}

impl SafeRoots {
    /// Does deleting `operand` take away `$HOME/.claude` (or all its
    /// contents), a Windows profile, or a direct entry of a profile?
    /// `Some(path)` names what it lands on.
    ///
    /// Undetermined inputs stay restrictive: with no home, any `.claude` is
    /// treated as the user's, and so is a relative one with no known cwd.
    pub(crate) fn protected_top(&self, operand: &str, cwd: Option<&str>) -> Option<String> {
        let home = self
            .home_real()
            .map(|h| h.trim_end_matches('/'))
            .filter(|h| h.starts_with('/'));
        let single_quoted = operand.starts_with('\'');
        let quoted = single_quoted || operand.starts_with('"');
        let mut text: String = operand
            .chars()
            .filter(|c| !matches!(c, '"' | '\''))
            .collect();
        let prefixes: &[&str] = match (quoted, single_quoted) {
            (_, true) => &[],
            (true, false) => &["${HOME}", "$HOME"],
            (false, false) => &["${HOME}", "$HOME", "~"],
        };
        let expanded = prefixes.iter().find_map(|p| {
            text.strip_prefix(p)
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
                .map(|rest| format!("{}{rest}", home.unwrap_or(UNKNOWN_HOME)))
        });
        if let Some(expanded) = expanded {
            text = expanded;
        }
        if text.is_empty() {
            return None;
        }
        if !text.starts_with('/') {
            let base = cwd.filter(|c| c.starts_with('/')).unwrap_or(UNKNOWN_HOME);
            // With no cwd a relative name is judged as if under the home.
            let base = match (base, home) {
                (UNKNOWN_HOME, Some(h)) => h,
                _ => base,
            };
            text = format!("{}/{text}", base.trim_end_matches('/'));
        }
        let lexical = normalize_abs(&text)?;
        let mut candidates = vec![lexical.clone()];
        // `rm` removes the final entry itself: resolve the parent only.
        if let Some((parent, name)) = lexical.rsplit_once('/') {
            let parent = if parent.is_empty() { "/" } else { parent };
            if let Some(real) = self.resolve(parent) {
                candidates.push(format!("{}/{name}", real.trim_end_matches('/')));
            }
        }
        candidates.into_iter().find(|path| {
            let comps: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
            in_windows_profile_top(&comps) || in_claude_top(&comps, home)
        })
    }
}
