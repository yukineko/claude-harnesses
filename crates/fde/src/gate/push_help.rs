//! 6b55d1e5: the two narrow excuses from the push-grant text scan in
//! [`super`]. Both are judged on the lexed command words
//! ([`crate::bashwords::simple_commands`]), never on raw text. Anything that
//! does not lex, or has a word that cannot be statically resolved (`$v`,
//! `$(...)`, backtick, glob), is NOT excused (fail closed).

/// True when `command` has exactly one `fde` simple command, it is exactly
/// `fde push-grant --help|-h` (program word `fde`, no wrapper, no assignment),
/// and every other simple command is a fully resolved
/// `head`/`tail`/`less`/`cat`/`grep`. Help text only; nothing is granted.
pub(crate) fn is_push_grant_help_only(command: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return false;
    };
    let mut fde_count = 0;
    for words in &cmds {
        let Some(resolved) = words
            .iter()
            .map(|w| w.as_deref())
            .collect::<Option<Vec<&str>>>()
        else {
            return false;
        };
        match resolved.as_slice() {
            ["fde", "push-grant", "--help" | "-h"] => fde_count += 1,
            ["head" | "tail" | "less" | "cat" | "grep", ..] => {}
            _ => return false,
        }
    }
    fde_count == 1
}

/// True when `command` lexes, is non-empty, and EVERY simple command is a
/// fully resolved `backlog add ...` (a quoted note that merely mentions the
/// verb is data, not an invocation). A chained other program, a wrapper or
/// an unresolved word is not excused.
pub(crate) fn is_backlog_add_only(command: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return false;
    };
    !cmds.is_empty()
        && cmds.iter().all(|words| {
            let resolved: Option<Vec<&str>> = words.iter().map(|w| w.as_deref()).collect();
            matches!(resolved.as_deref(), Some(["backlog", "add", ..]))
        })
}

/// 49285082: the indirect-spelling check for the push-grant rule. Text-level on
/// purpose: a `bash -c` / `sh -c` / `eval` payload is a quoted string inside the
/// command, so scanning the whole text also covers every nested payload, and it
/// needs no parse (a command that does not lex is still judged, fail closed).
/// True when the text scan [`super::invokes_fde_verb`] hits, or the command has `push-grant` as a delimiter-bounded word AND
/// either (a) it uses aliases or functions (`alias`, `shopt -s expand_aliases`,
/// `BASH_ALIASES`, `function`, `name()`), so a later word may stand for `fde`,
/// or (b) that word sits after a program word that is not literally `fde`
/// (`fde-*` or a path ending in `/fde`): `f push-grant`, `$F push-grant`. The
/// caller excuses only the exact delegated form, `--help`, backlog add and pure
/// text printers; this check never excuses anything itself.
pub(crate) fn indirect_push_grant(command: &str) -> bool {
    const VERB: &str = "push-grant";
    let is_delim = |c: char| c.is_whitespace() || "<>|;&()'\"`".contains(c);
    let aliasing = command.contains("()")
        || command.contains("BASH_ALIASES")
        || command
            .split(is_delim)
            .any(|t| matches!(t, "alias" | "expand_aliases" | "function"));
    super::invokes_fde_verb(command, VERB)
        || command.match_indices(VERB).any(|(i, _)| {
            let before = &command[..i];
            let after = &command[i + VERB.len()..];
            if !after.chars().next().is_none_or(is_delim)
                || !before.chars().next_back().is_none_or(is_delim)
            {
                return false;
            }
            if aliasing {
                return true;
            }
            let trimmed = before.trim_end_matches(char::is_whitespace);
            if trimmed.len() == before.len() {
                return false; // the verb itself starts the word
            }
            let word = trimmed.rsplit(is_delim).next().unwrap_or("");
            if word.is_empty() {
                return false;
            }
            let prefix =
                trimmed[..trimmed.len() - word.len()].trim_end_matches(char::is_whitespace);
            let at_program_position =
                prefix.is_empty() || prefix.ends_with([';', '&', '|', '(', '`', '\'', '"', '{']);
            let base = word.rsplit('/').next().unwrap_or("");
            at_program_position && !(base == "fde" || base.starts_with("fde-"))
        })
}
