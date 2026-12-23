//! Read-only passes for a Bash call that touches a registered target which is
//! *determined* unratified (an undetermined ratification never passes). Two
//! independent judgments, either one is enough:
//!
//! - [`crate::bashwords::read_only_for_unratified`] (S8), and
//! - [`closed_readonly`] (want 20ff0bb1): the whole command is one allowlisted
//!   call, or allowlisted calls joined only by single `|`. The list is
//!   `fde status|report|run next|resolve|evidence verify` (at most one TARGET),
//!   `git status|log|diff|show` and `ls cat head tail grep rg wc`.
//!
//! [`closed_readonly`] lexes strictly: anything it does not know (redirect of
//! either direction, `;`, `&`, `||`, `|&`, newline, subshell, `$`, backtick,
//! backslash, glob, brace, leading `~` or `#`, a quoted command name,
//! unterminated quote) is `false`; so is an `fde` TARGET spelled `ratify`.
//!
//! Not guaranteed: that `git` runs no external program. `git status|diff|show|log`
//! can run programs named in the repository's `.git/config` (`core.fsmonitor`,
//! `diff.external`, textconv drivers, pager) and refresh `.git/index`; only
//! the command-line options that ask for that or write a file are refused.

use super::Checked;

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
        ["git", "status" | "log" | "diff" | "show", args @ ..] => {
            !args.iter().any(|a| git_writes_or_execs(a))
        }
        ["fde", "status" | "report" | "resolve", rest @ ..]
        | ["fde", "run", "next", rest @ ..]
        | ["fde", "evidence", "verify", rest @ ..] => {
            // A `ratify` smuggled into the arguments stays refused.
            matches!(rest, [] | [_]) && !rest.iter().any(|t| t.starts_with('-') || *t == "ratify")
        }
        _ => false,
    }
}

/// `-o...`, or a long option that is (or abbreviates, as git accepts) one of
/// `--output`, `--ext-diff`, `--textconv`.
fn git_writes_or_execs(arg: &str) -> bool {
    if let Some(long) = arg.strip_prefix("--") {
        let name = long.split('=').next().unwrap_or(long);
        return !name.is_empty()
            && ["output", "ext-diff", "textconv"]
                .iter()
                .any(|full| full.starts_with(name));
    }
    arg.starts_with("-o")
}
