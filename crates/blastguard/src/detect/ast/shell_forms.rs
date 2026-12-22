//! Same-length source rewrite for two forms brush-parser 0.4.0 cannot read
//! but the shells do (backlog 4c9b5b32, review a86f F1):
//!
//! * `select NAME in WORDS; do BODY; done` -- brush has no `select`. It has
//!   the structure of `for NAME in WORDS; do BODY; done`, so the keyword is
//!   overwritten with `for   ` (six bytes for six).
//! * an unparenthesised `case` pattern `PAT)` -- brush's tokenizer closes an
//!   enclosing `$(` at that `)`. The blank before the pattern becomes `(`, so
//!   `PAT)` reads `(PAT)`, the form POSIX allows everywhere.
//!
//! Only ever tried *after* brush rejected the original text, so nothing that
//! parsed before is touched. Both edits are single-byte or same-length
//! overwrites: spans stay valid and the BODY commands are the program's real
//! commands. The scan is deliberately small: anything it does not model
//! (backticks, `${`, `$'`, heredocs, arithmetic, a pattern that cannot be
//! parenthesised without moving bytes) makes it return `None`, and the caller
//! keeps brush's own `Parse` refusal (fail closed).

#[derive(Clone, Copy)]
enum Ctx {
    Paren,
    /// Inside `case .. in ..`; `true` while a pattern is expected next.
    Case(bool),
}

fn is_delim(c: u8) -> bool {
    matches!(
        c,
        b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>'
    )
}

/// Skip a quoted run starting at `i` (`'` or `"`); `None` when unterminated or
/// when a double-quoted run holds an expansion the scan does not model.
fn skip_quoted(b: &[u8], mut i: usize) -> Option<usize> {
    let q = b[i];
    i += 1;
    while i < b.len() {
        match b[i] {
            c if c == q => return Some(i + 1),
            b'\\' if q == b'"' => i += 2,
            b'`' if q == b'"' => return None,
            b'$' if q == b'"' && matches!(b.get(i + 1), Some(b'(' | b'{')) => return None,
            _ => i += 1,
        }
    }
    None
}

/// The word at `i` when it is plain bytes only, delimited on both sides.
fn plain_word(b: &[u8], i: usize) -> &[u8] {
    let mut j = i;
    while j < b.len() && !is_delim(b[j]) && !matches!(b[j], b'\'' | b'"' | b'\\' | b'$' | b'`') {
        j += 1;
    }
    if j < b.len() && !is_delim(b[j]) {
        return &[];
    }
    &b[i..j]
}

/// Rewrite `src` as described in the module doc; `None` when no edit applies
/// or the scan met something it does not model.
pub(super) fn rewrite(src: &str) -> Option<String> {
    let b = src.as_bytes();
    let mut out = b.to_vec();
    let mut stack: Vec<Ctx> = Vec::new();
    let mut edited = false;
    let mut cmd = true;
    let mut in_word = false;
    let mut i = 0;
    while i < b.len() {
        if let Some(Ctx::Case(true)) = stack.last() {
            // between `in` / `;;` and the next pattern or `esac`
            while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n') {
                i += 1;
            }
            if i >= b.len() {
                return None;
            }
            if plain_word(b, i) == b"esac" {
                stack.pop();
                i += 4;
                in_word = false;
                cmd = false;
                continue;
            }
            if b[i] == b'(' {
                // already parenthesised: skip to its `)`
                let mut j = i + 1;
                while j < b.len() && b[j] != b')' {
                    if matches!(b[j], b'\'' | b'"') {
                        j = skip_quoted(b, j)?;
                    } else {
                        j += 1;
                    }
                }
                i = j + 1;
            } else {
                let p = i;
                if p == 0 || !matches!(b[p - 1], b' ' | b'\t') {
                    return None;
                }
                let mut depth = 0usize;
                let mut j = p;
                loop {
                    let c = *b.get(j)?;
                    match c {
                        b'\'' | b'"' => j = skip_quoted(b, j)?,
                        b'\\' => j += 2,
                        b'`' | b'\n' => return None,
                        b'$' if matches!(b.get(j + 1), Some(b'(' | b'{' | b'\'')) => return None,
                        b'(' if j > p && matches!(b[j - 1], b'@' | b'?' | b'*' | b'+' | b'!') => {
                            depth += 1;
                            j += 1;
                        }
                        b'(' => return None,
                        b')' if depth > 0 => {
                            depth -= 1;
                            j += 1;
                        }
                        b')' => break,
                        _ => j += 1,
                    }
                }
                out[p - 1] = b'(';
                edited = true;
                i = j + 1;
            }
            *stack.last_mut()? = Ctx::Case(false);
            cmd = true;
            in_word = false;
            continue;
        }
        let c = b[i];
        match c {
            b' ' | b'\t' => {
                in_word = false;
                i += 1;
            }
            b'\n' => {
                in_word = false;
                cmd = true;
                i += 1;
            }
            b'\\' => {
                i += 2;
                in_word = true;
                cmd = false;
            }
            b'\'' | b'"' => {
                i = skip_quoted(b, i)?;
                in_word = true;
                cmd = false;
            }
            b'`' => return None,
            b'#' if !in_word => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b';' => {
                in_word = false;
                cmd = true;
                if let Some(Ctx::Case(false)) = stack.last() {
                    if b.get(i + 1) == Some(&b';') {
                        i += 2;
                        if b.get(i) == Some(&b'&') {
                            i += 1;
                        }
                        *stack.last_mut()? = Ctx::Case(true);
                        continue;
                    }
                    if b.get(i + 1) == Some(&b'&') {
                        i += 2;
                        *stack.last_mut()? = Ctx::Case(true);
                        continue;
                    }
                }
                i += 1;
            }
            b'&' | b'|' => {
                in_word = false;
                cmd = true;
                i += 1;
            }
            b'<' if b.get(i + 1) == Some(&b'<') => return None,
            b'<' | b'>' => {
                in_word = false;
                i += 1;
            }
            b'$' => match b.get(i + 1) {
                Some(b'(') if b.get(i + 2) == Some(&b'(') => return None,
                Some(b'(') => {
                    stack.push(Ctx::Paren);
                    cmd = true;
                    in_word = false;
                    i += 2;
                }
                Some(b'{' | b'\'') => return None,
                _ => {
                    in_word = true;
                    cmd = false;
                    i += 1;
                }
            },
            b'(' => {
                if b.get(i + 1) == Some(&b'(') {
                    return None;
                }
                stack.push(Ctx::Paren);
                cmd = true;
                in_word = false;
                i += 1;
            }
            b')' => {
                if !matches!(stack.pop(), Some(Ctx::Paren)) {
                    return None;
                }
                in_word = false;
                cmd = false;
                i += 1;
            }
            _ => {
                if in_word {
                    i += 1;
                    continue;
                }
                let w = plain_word(b, i);
                let was_cmd = cmd;
                if was_cmd && w == b"select" {
                    out[i..i + 6].copy_from_slice(b"for   ");
                    edited = true;
                }
                if was_cmd && w == b"esac" && matches!(stack.last(), Some(Ctx::Case(false))) {
                    stack.pop();
                } else if was_cmd && w == b"case" {
                    // `case SUBJECT in`: the subject is one simple word
                    let mut j = i + 4;
                    while j < b.len() && matches!(b[j], b' ' | b'\t') {
                        j += 1;
                    }
                    let s = j;
                    while j < b.len() && !is_delim(b[j]) {
                        match b[j] {
                            b'\'' | b'"' => j = skip_quoted(b, j)?,
                            b'$' if matches!(b.get(j + 1), Some(b'(' | b'{' | b'\'')) => {
                                return None
                            }
                            b'`' | b'\\' => return None,
                            _ => j += 1,
                        }
                    }
                    if j == s {
                        return None;
                    }
                    while j < b.len() && matches!(b[j], b' ' | b'\t' | b'\n') {
                        j += 1;
                    }
                    if plain_word(b, j) != b"in" {
                        return None;
                    }
                    stack.push(Ctx::Case(true));
                    i = j + 2;
                    in_word = false;
                    cmd = false;
                    continue;
                }
                let keeps = was_cmd
                    && matches!(
                        w,
                        b"do" | b"then" | b"else" | b"elif" | b"if" | b"while" | b"until" | b"!"
                    );
                cmd = keeps;
                in_word = true;
                i += w.len().max(1);
            }
        }
    }
    if !edited || !stack.is_empty() {
        return None;
    }
    String::from_utf8(out).ok()
}
