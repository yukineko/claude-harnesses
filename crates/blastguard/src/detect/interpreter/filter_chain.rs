//! Where does a `python -c` program's stdout go? (review R79-1, backlog 19d77004)
//!
//! The `=word` carve-out (`ProgramTextSink::equals_word_is_operator`) proves
//! only that every LITERAL `>=` of the program is Python syntax. A program can
//! still BUILD `>=word` at runtime (`'>'+'=ls'`, `chr(62)+chr(61)`,
//! `bytes([62,61]).decode()`), and proving it never prints one is undecidable.
//! So the carve-out also depends on where the output goes: it is kept only when
//! the whole command line is ONE python stage whose stdout ends at the terminal
//! or in a short chain of pure text filters. Anything else, or anything this
//! scan cannot read with certainty, answers `false` (the candidate is kept and
//! denied, as before the carve-out).

/// Filters whose only effect is to transform stdin to stdout.
const FILTERS: &[&str] = &[
    "cat", "cut", "head", "tail", "grep", "wc", "sort", "uniq", "tr", "jq", "less",
];

/// True ONLY when `command` is exactly `python… [args] [| filter [args]]…`:
///
///   * no `&&`, `||`, `;`, `&`, newline, redirection (`>`, `<`, a here-document),
///     `(`, `)`, `{`, `}`, backslash, `$` or backtick outside single quotes (a
///     `$` / backtick inside double quotes also refuses): no other segment, no
///     file written, no expansion;
///   * stage 0 starts with a `python*` word;
///   * every later stage is plain words (no quote) starting with one of
///     [`FILTERS`], and passes [`filter_args_are_pure`] (`cat` takes no file,
///     `sort` / `uniq` / `less` have no option that writes or runs a program).
pub(in crate::detect) fn python_output_ends_in_filters(command: &str) -> bool {
    let Some(stages) = split_stages(command) else {
        return false;
    };
    let Some((first, filters)) = stages.split_first() else {
        return false;
    };
    let head = first.split_whitespace().next().unwrap_or("");
    head.starts_with("python")
        && head
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        && filters.iter().all(|s| filter_stage_is_pure(s))
}

/// Split `command` on unquoted `|`; `None` when any other shell construct
/// appears outside quotes (see [`python_output_ends_in_filters`]).
fn split_stages(command: &str) -> Option<Vec<String>> {
    let mut stages = Vec::new();
    let mut cur = String::new();
    let (mut single, mut double) = (false, false);
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if single {
            single = c != '\'';
            cur.push(c);
            continue;
        }
        if double {
            match c {
                '$' | '`' => return None,
                '\\' => {
                    cur.push(c);
                    cur.push(chars.next()?);
                    continue;
                }
                '"' => double = false,
                _ => {}
            }
            cur.push(c);
            continue;
        }
        match c {
            '\'' => single = true,
            '"' => double = true,
            // Exactly ` 2>&1` (stderr joins the same stream; no file is named).
            '>' if cur.ends_with(" 2") && {
                let mut rest = chars.clone();
                rest.next() == Some('&')
                    && rest.next() == Some('1')
                    && rest.next().is_none_or(|n| n.is_whitespace() || n == '|')
            } =>
            {
                chars.next();
                chars.next();
                cur.push_str(">&1");
                continue;
            }
            '|' => {
                if matches!(chars.peek(), Some('|' | '&')) {
                    return None;
                }
                stages.push(std::mem::take(&mut cur));
                continue;
            }
            ';' | '&' | '>' | '<' | '(' | ')' | '{' | '}' | '\\' | '$' | '`' | '\n' | '\r' => {
                return None
            }
            _ => {}
        }
        cur.push(c);
    }
    if single || double {
        return None;
    }
    stages.push(cur);
    Some(stages)
}

fn filter_stage_is_pure(stage: &str) -> bool {
    if !stage.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                ' ' | '\t' | '-' | '_' | '.' | ',' | ':' | '=' | '/' | '@' | '%' | '+'
            )
    }) {
        return false;
    }
    let words: Vec<&str> = stage.split_whitespace().collect();
    match words.split_first() {
        Some((name, args)) => FILTERS.contains(name) && filter_args_are_pure(name, args),
        None => false,
    }
}

fn filter_args_are_pure(name: &str, args: &[&str]) -> bool {
    let positional = |a: &&str| !a.starts_with('-');
    match name {
        // `cat FILE` is a file operand; the carve-out wants a filter on stdin.
        "cat" => !args.iter().any(positional),
        // `sort -o FILE` / `--output` / `--compress-program`, `less -o` / `-O`
        // (log file) and `uniq IN OUT` write or run something: short flags
        // without o/O only; `uniq` takes numeric option values only.
        "sort" | "uniq" | "less" => args.iter().all(|a| {
            if let Some(flags) = a.strip_prefix('-') {
                !flags.starts_with('-') && !flags.contains(['o', 'O'])
            } else {
                name != "uniq" && name != "less" || a.chars().all(|c| c.is_ascii_digit())
            }
        }),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::python_output_ends_in_filters as f;

    #[test]
    fn terminal_and_pure_filters_only() {
        assert!(f(r#"python3 -c "print(1>=2)""#));
        assert!(f(r#"python3 -c "print(1>=2)" | cat"#));
        assert!(f(r#"python3 -c 'x' | grep a | sort -r | head -5"#));
        assert!(f(r#"python3 -c "x" 2>&1 | cat"#));
        assert!(!f(r#"python3 -c "x" 2>&1x | cat"#));
        assert!(!f(r#"python3 -c "x" 2>&2 | cat"#));
        assert!(!f(r#"python3 -c "x" 2>f | cat"#));
        assert!(!f(r#"python3 -c "x" | ssh host"#));
        assert!(!f(r#"python3 -c "x" | cat > s.sh"#));
        assert!(!f(r#"python3 -c "x" > s.sh && sh s.sh"#));
        assert!(!f(r#"python3 -c "x" | cat file"#));
        assert!(!f(r#"python3 -c "x" | sort -o out"#));
        assert!(!f(r#"python3 -c "x" | sort --output=out"#));
        assert!(!f(r#"python3 -c "x" | uniq a b"#));
        assert!(!f(r#"python3 -c "x"; sh"#));
        assert!(!f(r#"python3 -c "x" || sh"#));
        assert!(!f(r#"python3 -c "$(id)""#));
        assert!(!f(r#"echo | python3 -c "x""#));
        assert!(!f(r#"python3 -c "x"#));
        assert!(!f(""));
    }
}
