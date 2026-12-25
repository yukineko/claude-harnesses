//! Read-only passes for a Bash call that touches a registered target which is
//! *determined* unratified (an undetermined ratification never passes). Two
//! independent judgments, either one is enough:
//!
//! - [`crate::bashwords::read_only_for_unratified`] (S8), and
//! - [`closed_readonly`] (want 20ff0bb1): the whole command is one allowlisted
//!   call, or allowlisted calls joined only by single `|`. The list is
//!   `fde status|report|run next|resolve|evidence verify` (at most one TARGET),
//!   `ls cat head tail grep rg wc`. The `fde` command word of these calls is
//!   the bare `fde` or the absolute path of the installed plugin binary
//!   (`is_installed_fde_bin`), as for `fde wait`. `fde begin` is not on this
//!   list and is allowed only as the bare `fde`.
//!
//! [`closed_readonly`] lexes strictly: anything it does not know (redirect of
//! either direction, `;`, `&`, `||`, `|&`, newline, subshell, `$`, backtick,
//! backslash, glob, brace, leading `~` or `#`, a quoted command name,
//! unterminated quote) is `false`; so is an `fde` TARGET spelled `ratify`.
//!
//! `git` is not on the list (security ruling 2026-12-23): `git status|log|diff|show`
//! can run programs named in the target's `.git/config` (`core.fsmonitor`,
//! `diff.external`, textconv drivers, pager). Only the narrower `git` forms of
//! the S8 judgment pass.

use super::{is_installed_fde_bin, Checked};

/// Whether the call passes for a determined-unratified target (see the module doc).
pub(super) fn passes_unratified<R, E>(reason: &Result<R, E>, checked: &Checked) -> bool {
    match (reason, checked) {
        (Ok(_), Checked::Bash { command, .. }) => {
            crate::bashwords::read_only_for_unratified(command) || closed_readonly(command)
        }
        _ => false,
    }
}

/// Whether `command` is allowlisted calls joined only by `|` (see the module doc).
fn closed_readonly(command: &str) -> bool {
    pipeline_words(command).is_some_and(|segs| segs.iter().all(|s| allowed_call(s)))
}

/// The literal words of each pipeline segment; `None` for anything outside the
/// strict grammar of the module doc.
fn pipeline_words(command: &str) -> Option<Vec<Vec<String>>> {
    let mut segs: Vec<Vec<String>> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        // The command name is never quoted (`'fde' status` stays refused).
        if segs.last()?.is_empty() && matches!(c, '\'' | '"') {
            return None;
        }
        match c {
            ' ' | '\t' => segs.last_mut()?.extend(word.take()),
            // `||` and `|&` fail here: the next segment is empty, or `&` is refused.
            '|' => {
                segs.last_mut()?.extend(word.take());
                segs.push(Vec::new());
            }
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        q => w.push(q),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' | '\\' => return None,
                        q => w.push(q),
                    }
                }
            }
            '~' | '#' => {
                // Expansion / comment at a word start (`~` also after `=`).
                let w = word.as_mut()?;
                if c == '~' && w.ends_with(['=', ':']) {
                    return None;
                }
                w.push(c);
            }
            c if c.is_ascii_alphanumeric()
                || "-_./=:,@+%^".contains(c)
                || (!c.is_ascii() && !c.is_control()) =>
            {
                word.get_or_insert_with(String::new).push(c);
            }
            _ => return None,
        }
    }
    segs.last_mut()?.extend(word);
    Some(segs)
}

/// Whether one segment's words are an allowlisted read-only call.
fn allowed_call(words: &[String]) -> bool {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["ls" | "cat" | "head" | "tail" | "grep" | "wc", ..] => true,
        ["rg", args @ ..] => !args.iter().any(|a| {
            // `--hostname-bin` runs a program too.
            let name = a.split('=').next().unwrap_or(a);
            matches!(name, "--pre" | "--pre-glob" | "--hostname-bin")
        }),
        [cmd, "status" | "report" | "resolve", rest @ ..]
        | [cmd, "run", "next", rest @ ..]
        | [cmd, "evidence", "verify", rest @ ..]
            if *cmd == "fde" || is_installed_fde_bin(cmd) =>
        {
            // A `ratify` smuggled into the arguments stays refused.
            matches!(rest, [] | [_]) && !rest.iter().any(|t| t.starts_with('-') || *t == "ratify")
        }
        _ => false,
    }
}
