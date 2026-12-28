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
