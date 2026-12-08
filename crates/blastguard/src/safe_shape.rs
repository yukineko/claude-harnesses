//! Safe-shape allowlist for Bash commands (backlog 225d0cdf; user ruling 2026-12-08,
//! verbatim): "利便性は確保したいが、複雑なもので破壊することをよしとしない、なので
//! 複雑なものはdeny。その上で安全が保証されているものはできるだけallow" /
//! "安全を保証するためにblastguardを複雑にしすぎない" /
//! "テクニカルな手法はすべてDenyする" / "commandのadvisoryはあってもいい".
//!
//! This module only REJECTS. It never interprets a complex form, so there is no
//! analysis to get wrong: anything outside the shapes below is a Deny whose reason
//! tells the author to rewrite it as a simple command or an `&&` chain.
//!
//! Safe shapes (everything else is refused): literal-word simple commands, quoted
//! literals, `cd <literal> &&` prefixes, `&&` chains, pipes, literal redirects,
//! heredocs whose delimiter is quoted, and globs.
//!
//! Refused: `$` expansion of any kind (`$VAR`, `${}`, `$(..)`, `$((..))`, also inside
//! double quotes), backticks, `{..}` (brace expansion / brace group), `( )` (subshell,
//! function definition, `<(..)`, `>(..)`), `;`, `||`, `&`, newline-separated lists,
//! `#` comments, unquoted heredoc delimiters, and the command words
//! `for while until if then do done fi case esac select function coproc eval alias`.
//!
//! An unterminated quote or heredoc is refused too (cannot determine -> restrictive).

/// Prefix of every Deny reason built here (the mission filter keeps it).
pub const REASON_PREFIX: &str = "blastguard: complex shell syntax is denied";

const KEYWORDS: &[&str] = &[
    "for", "while", "until", "if", "then", "do", "done", "fi", "case", "esac", "select",
    "function", "coproc", "eval", "alias",
];

fn refuse(what: &str, rewrite: &str) -> String {
    format!("{REASON_PREFIX} ({what}). Rewrite it as a simple command or an && chain: {rewrite}")
}

/// `Some(reason)` when `cmd` is outside the safe shapes; `None` when it is a safe shape.
pub fn violation(cmd: &str) -> Option<String> {
    scan(cmd).err()
}

#[derive(Default)]
struct Word {
    text: String,
    quoted: bool,
}

#[allow(unused_assignments)] // end_word! also expands just before `return`
fn scan(cmd: &str) -> Result<(), String> {
    let c: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    let mut word = Word::default();
    let mut in_word = false;
    // First word of the current simple command not yet seen.
    let mut at_cmd = true;
    let mut after_redirect = false;
    // Heredoc delimiters whose bodies start at the next newline: (delim, strip_tabs).
    let mut pending: Vec<(String, bool)> = Vec::new();

    // Ends the current word; returns Err if it is a refused command word.
    macro_rules! end_word {
        () => {
            if in_word {
                if after_redirect {
                    after_redirect = false;
                } else if at_cmd {
                    let is_assign = !word.quoted
                        && word
                            .text
                            .split_once('=')
                            .is_some_and(|(n, _)| {
                                !n.is_empty()
                                    && n.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                            });
                    if !is_assign {
                        if !word.quoted && KEYWORDS.contains(&word.text.as_str()) {
                            return Err(refuse(
                                &format!("`{}` is shell control syntax", word.text),
                                "write one command per call (loops: one simple command per target; `;` -> &&)",
                            ));
                        }
                        at_cmd = false;
                    }
                }
                word = Word::default();
                in_word = false;
            }
        };
    }

    while i < c.len() {
        let ch = c[i];
        match ch {
            '\'' => {
                in_word = true;
                word.quoted = true;
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err(refuse("unterminated quote", "close the quote")),
                        Some('\'') => break,
                        Some(x) => word.text.push(*x),
                    }
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                in_word = true;
                word.quoted = true;
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err(refuse("unterminated quote", "close the quote")),
                        Some('"') => break,
                        Some('$') | Some('`') => {
                            return Err(refuse(
                                "expansion inside double quotes",
                                "write the literal value instead of $VAR / $(...) / backticks",
                            ))
                        }
                        Some('\\') => {
                            i += 1;
                            if let Some(x) = c.get(i) {
                                word.text.push(*x);
                            }
                        }
                        Some(x) => word.text.push(*x),
                    }
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                i += 1;
                match c.get(i) {
                    // Line continuation joins lines; it is not a list separator.
                    Some('\n') => {}
                    Some(x) => {
                        in_word = true;
                        word.quoted = true;
                        word.text.push(*x);
                    }
                    None => {
                        return Err(refuse(
                            "dangling backslash",
                            "remove the trailing backslash",
                        ))
                    }
                }
                i += 1;
            }
            '$' | '`' => {
                return Err(refuse(
                    "variable expansion or command substitution",
                    "write the literal value instead of $VAR / ${..} / $(...) / backticks",
                ))
            }
            '{' | '}' => {
                return Err(refuse(
                    "brace expansion or brace group",
                    "list each path explicitly in a simple command (quote a literal '{}')",
                ))
            }
            '(' | ')' => {
                return Err(refuse(
                    "subshell, function definition or process substitution",
                    "run each command as its own simple command joined by &&",
                ))
            }
            ';' => {
                return Err(refuse(
                    "`;` list",
                    "join the commands with && (or issue separate calls)",
                ))
            }
            '#' if !in_word => {
                return Err(refuse("comment", "remove the comment from the command"))
            }
            ' ' | '\t' => {
                end_word!();
                i += 1;
            }
            '\n' => {
                end_word!();
                if pending.is_empty() {
                    // Trailing newlines are harmless; a command after one is a list.
                    if c[i..].iter().all(|x| x.is_whitespace()) {
                        return Ok(());
                    }
                    return Err(refuse(
                        "newline-separated list",
                        "join the commands with && (or issue separate calls)",
                    ));
                }
                i += 1;
                for (delim, strip) in std::mem::take(&mut pending) {
                    loop {
                        if i >= c.len() {
                            return Err(refuse("unterminated heredoc", "terminate the heredoc"));
                        }
                        let end = c[i..]
                            .iter()
                            .position(|x| *x == '\n')
                            .map_or(c.len(), |p| i + p);
                        let line: String = c[i..end].iter().collect();
                        let line = if strip {
                            line.trim_start_matches('\t')
                        } else {
                            line.as_str()
                        };
                        let done = line == delim;
                        i = (end + 1).min(c.len());
                        if done {
                            break;
                        }
                        if end >= c.len() {
                            return Err(refuse("unterminated heredoc", "terminate the heredoc"));
                        }
                    }
                }
                // The text after the terminator starts a new line: only blanks are fine.
                if c[i..].iter().all(|x| x.is_whitespace()) {
                    return Ok(());
                }
                return Err(refuse(
                    "command after a heredoc",
                    "put the heredoc command last, joined to earlier ones with &&",
                ));
            }
            '&' => {
                let prev_redirect = i > 0 && (c[i - 1] == '>' || c[i - 1] == '<');
                if c.get(i + 1) == Some(&'&') && !prev_redirect {
                    end_word!();
                    at_cmd = true;
                    i += 2;
                } else if prev_redirect || c.get(i + 1) == Some(&'>') {
                    // `2>&1`, `>&2`, `&>file`: a literal redirect.
                    in_word = true;
                    word.text.push('&');
                    i += 1;
                } else {
                    return Err(refuse(
                        "background `&`",
                        "run it in a plain call and join with &&",
                    ));
                }
            }
            '|' => {
                if c.get(i + 1) == Some(&'|') {
                    return Err(refuse("`||` list", "use && or separate calls"));
                }
                end_word!();
                at_cmd = true;
                i += 1;
            }
            '<' | '>' => {
                // A leading fd number belongs to the redirect, not to the command.
                if in_word && !word.quoted && word.text.chars().all(|x| x.is_ascii_digit()) {
                    word = Word::default();
                    in_word = false;
                } else {
                    end_word!();
                }
                if c.get(i + 1) == Some(&'(') {
                    return Err(refuse(
                        "process substitution",
                        "write the intermediate result to a file",
                    ));
                }
                if ch == '<' && c.get(i + 1) == Some(&'<') && c.get(i + 2) != Some(&'<') {
                    let mut j = i + 2;
                    let strip = c.get(j) == Some(&'-');
                    if strip {
                        j += 1;
                    }
                    while matches!(c.get(j), Some(' ') | Some('\t')) {
                        j += 1;
                    }
                    let delim = match c.get(j) {
                        Some(&q) if q == '\'' || q == '"' => {
                            let s = j + 1;
                            let Some(e) = c[s..].iter().position(|x| *x == q) else {
                                return Err(refuse("unterminated quote", "close the quote"));
                            };
                            j = s + e + 1;
                            c[s..s + e].iter().collect::<String>()
                        }
                        Some('\\') => {
                            let s = j + 1;
                            let mut e = s;
                            while e < c.len() && !c[e].is_whitespace() && !"|&;<>()".contains(c[e])
                            {
                                e += 1;
                            }
                            j = e;
                            c[s..e].iter().collect::<String>()
                        }
                        _ => {
                            return Err(refuse(
                                "heredoc with an unquoted delimiter",
                                "quote the delimiter (<<'EOF') so the body is literal",
                            ))
                        }
                    };
                    if delim.is_empty() || delim.contains(['$', '`']) {
                        return Err(refuse(
                            "heredoc delimiter",
                            "use a plain quoted word such as <<'EOF'",
                        ));
                    }
                    pending.push((delim, strip));
                    after_redirect = false;
                    i = j;
                } else {
                    // `<`, `<<<`, `>`, `>>`, `>|`: the next word is the redirect target.
                    i += 1;
                    while matches!(c.get(i), Some('<') | Some('>') | Some('|')) {
                        i += 1;
                    }
                    after_redirect = true;
                }
            }
            x => {
                in_word = true;
                word.text.push(x);
                i += 1;
            }
        }
    }
    if !pending.is_empty() {
        return Err(refuse("unterminated heredoc", "terminate the heredoc"));
    }
    end_word!();
    Ok(())
}
