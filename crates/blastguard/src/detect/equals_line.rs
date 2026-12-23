//! zsh equals expansion on the text of a line (ruling 2026-11-30, backlog 544c28be): an unquoted
//! word-initial `=word` is the PATH program `word`. The checks that key on a command name (the
//! mission filter, the main checkout delete rules, the push rules) otherwise see no `rm` / `git`.
//!
//! `=cd` / `=pushd` / `=popd` stay as written: an external program does not move the shell's
//! directory. A quoted or escaped `=` is not expanded by zsh and stays too.
//!
//! The same reading is applied to each program a line hands to a shell (`sh -c '=git push -f'`,
//! `eval`, heredoc bodies; backlog 968734ed): `embedded_overlay` runs the overlay on every
//! payload, bounded by its `EMBEDDED_DEPTH`, so a payload is judged at least as strictly as the
//! same text typed at top level.

/// The line as zsh runs it, or `None` when it holds no `=word` to expand.
pub(super) fn expand(line: &str) -> Option<String> {
    if !line.contains('=') {
        return None;
    }
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut word_start = true;
    let mut changed = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
        } else if c == '=' && word_start && names_a_program(line.get(i + 1..).unwrap_or("")) {
            word_start = false;
            changed = true;
            continue;
        }
        out.push(c);
        word_start = quote.is_none() && (c.is_whitespace() || ";&|({`".contains(c));
    }
    changed.then_some(out)
}

/// Does `rest` (the text after a `=`) start with a program name other than a directory builtin?
fn names_a_program(rest: &str) -> bool {
    let name = rest
        .split(|c: char| !(c.is_ascii_alphanumeric() || "._+-".contains(c)))
        .next()
        .unwrap_or("");
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !matches!(name, "cd" | "pushd" | "popd")
}
