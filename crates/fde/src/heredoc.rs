//! Quoted here-document bodies for the gate's Bash word check (fde-t14 R2).
//!
//! The shell does not expand a quoted here-document body (`<<'X'`, `<<"X"`,
//! `<<-'X'`, `<<-"X"`), so its text is data, not words. [`strip_quoted_bodies`]
//! removes those bodies (and their terminator lines) before the lexer sees the
//! command. Everything it is not sure about is left in place, so the
//! historical, restrictive judgement applies:
//!
//! * unquoted here-documents (the shell expands them) are kept;
//! * `<<<` (here-string), a `<<` inside quotes, a comment or `((` arithmetic
//!   is not a here-document;
//! * a delimiter that is not exactly one quoted word, or an unquoted one that
//!   is not a plain word, stops stripping for that line;
//! * a quoted body with no terminator line is kept whole (its words are judged
//!   as before), whether or not the command ends with a newline;
//!
//! This only changes which words the gate resolves. It does not make a body
//! safe to run: `bash <<'X'` still executes its body, and that is outside what
//! the word check can see.

/// One here-document opened on the current line, waiting for its body.
struct Pending {
    delim: Vec<char>,
    /// `<<-`: leading tabs of the terminator line are ignored.
    dash: bool,
    /// The delimiter was quoted, so the body is data.
    quoted: bool,
}

fn is_op(c: char) -> bool {
    c.is_whitespace() || ";&|()<>".contains(c)
}

/// Does the line `line` terminate a here-document with delimiter `p.delim`?
fn terminates(line: &[char], p: &Pending) -> bool {
    let mut s = line;
    if p.dash {
        while let [first, rest @ ..] = s {
            if *first == '\t' {
                s = rest;
            } else {
                break;
            }
        }
    }
    s == p.delim.as_slice()
}

/// Read the delimiter that follows `<<` / `<<-` at `i` (after the operator).
/// `Some((pending, next_index))`, or `None` when the form is not understood.
fn read_delim(chars: &[char], mut i: usize, dash: bool) -> Option<(Pending, usize)> {
    while matches!(chars.get(i), Some(' ' | '\t')) {
        i += 1;
    }
    let first = *chars.get(i)?;
    if first == '\'' || first == '"' {
        let start = i + 1;
        let mut j = start;
        while let Some(&c) = chars.get(j) {
            if c == first {
                break;
            }
            if c == '\n' {
                return None;
            }
            // A backslash or `$` would make the delimiter's meaning unclear.
            if first == '"' && (c == '\\' || c == '$' || c == '`') {
                return None;
            }
            j += 1;
        }
        if chars.get(j) != Some(&first) || j == start {
            return None;
        }
        // The word must end at the closing quote (`<<'A'b` has delimiter `Ab`).
        if chars.get(j + 1).is_some_and(|&c| !is_op(c)) {
            return None;
        }
        return Some((
            Pending {
                delim: chars[start..j].to_vec(),
                dash,
                quoted: true,
            },
            j + 1,
        ));
    }
    // Unquoted: a plain word only; anything fancy is "not understood".
    let start = i;
    let mut j = i;
    while let Some(&c) = chars.get(j) {
        if is_op(c) {
            break;
        }
        if "'\"\\$`{*?[".contains(c) {
            return None;
        }
        j += 1;
    }
    if j == start {
        return None;
    }
    Some((
        Pending {
            delim: chars[start..j].to_vec(),
            dash,
            quoted: false,
        },
        j,
    ))
}

/// `command` with the bodies (and terminator lines) of quoted here-documents
/// removed. See the module doc for what is deliberately left in.
pub fn strip_quoted_bodies(command: &str) -> String {
    strip_bodies(command, false)
}

/// Like [`strip_quoted_bodies`], and additionally removes the body of an
/// unquoted here-document that contains no command substitution (`$(` or a
/// backtick anywhere in it): the shell expands such a body but cannot run
/// anything from it, so its words are text. An unquoted body with `$(`, `` ` ``
/// (including the arithmetic `$((`) is kept, so what it could execute is still
/// seen. Used by the `fde` subcommand check (R2 of fde-gate-fp), where a body
/// line such as `fde $x` is data; the path-word check keeps using
/// [`strip_quoted_bodies`].
pub fn strip_inert_bodies(command: &str) -> String {
    strip_bodies(command, true)
}

fn strip_bodies(command: &str, inert_unquoted: bool) -> String {
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len());
    let mut pending: Vec<Pending> = Vec::new();
    // Set when a `<<` on the current line was not understood: the bodies after
    // it cannot be located, so nothing on this line is stripped.
    let mut poisoned = false;
    let mut arith = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                out.push(c);
                if let Some(&n) = chars.get(i + 1) {
                    out.push(n);
                }
                i += 2;
            }
            '\'' | '"' => {
                // Copy a quoted span verbatim; an unterminated one ends the scan.
                out.push(c);
                i += 1;
                while i < chars.len() && chars[i] != c {
                    if c == '"' && chars[i] == '\\' && i + 1 < chars.len() {
                        out.push(chars[i]);
                        i += 1;
                    }
                    out.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    out.push(c);
                    i += 1;
                }
            }
            '#' if i == 0 || is_op(chars[i - 1]) => {
                // Comment (like the shell, only at a word start): copy to end of line.
                while i < chars.len() && chars[i] != '\n' {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            '(' if chars.get(i + 1) == Some(&'(') => {
                arith += 1;
                out.push_str("((");
                i += 2;
            }
            ')' if arith > 0 && chars.get(i + 1) == Some(&')') => {
                arith -= 1;
                out.push_str("))");
                i += 2;
            }
            '<' if chars.get(i + 1) == Some(&'<') => {
                if chars.get(i + 2) == Some(&'<') {
                    // here-string `<<<`
                    out.push_str("<<<");
                    i += 3;
                    continue;
                }
                let dash = chars.get(i + 2) == Some(&'-');
                let after = i + if dash { 3 } else { 2 };
                out.extend(&chars[i..after]);
                if arith > 0 {
                    i = after;
                    continue;
                }
                match read_delim(&chars, after, dash) {
                    Some((p, next)) => {
                        // Copy the delimiter word as is; it stays a word.
                        out.extend(&chars[after..next]);
                        pending.push(p);
                        i = next;
                    }
                    None => {
                        poisoned = true;
                        i = after;
                    }
                }
            }
            '\n' => {
                out.push('\n');
                i += 1;
                if pending.is_empty() {
                    poisoned = false;
                    continue;
                }
                let list = std::mem::take(&mut pending);
                let skip = poisoned;
                poisoned = false;
                let mut stopped = false;
                for p in &list {
                    // Locate the terminator line of this body.
                    let mut ls = i;
                    let mut found: Option<(usize, usize)> = None;
                    while ls <= chars.len() {
                        let le = chars[ls..]
                            .iter()
                            .position(|&x| x == '\n')
                            .map_or(chars.len(), |k| ls + k);
                        if ls == chars.len() {
                            break;
                        }
                        if terminates(&chars[ls..le], p) {
                            found = Some((ls, (le + 1).min(chars.len())));
                            break;
                        }
                        ls = le + 1;
                    }
                    let inert = inert_unquoted
                        && found.is_some_and(|(ls, _)| {
                            let body = &chars[i..ls];
                            !body.contains(&'`') && !body.windows(2).any(|w| w == ['$', '('])
                        });
                    let strip = (p.quoted || inert) && !skip;
                    match found {
                        Some((_, next)) => {
                            if !strip {
                                out.extend(&chars[i..next]);
                            }
                            i = next;
                        }
                        None => {
                            // No terminator line: the body is not provably a body,
                            // so nothing is stripped (restrictive).
                            out.extend(&chars[i..]);
                            i = chars.len();
                            stopped = true;
                        }
                    }
                    if stopped {
                        break;
                    }
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}
