//! Three-valued split of a command line into list segments (spec
//! `docs/specs/blastguard-declarative-rules.md` §8.1, user rulings 2026-12-02).
//!
//! Ruling (verbatim): 「コマンド分割はわからないなら不明→Denyでいい。pipeは分割では
//! なく一つのものととらえたい。あくまで;がベースで考えてくれていればそれでいい」.
//!
//! * Separators: `;`, newline, `&&`, `||`, `&` (background). A `|` is NOT a
//!   separator: a pipeline is one segment.
//! * The result is a [`Determination`]: `Known(segments)` only when every
//!   separator position is certain. A line whose separator positions would be a
//!   guess is `Undetermined`, with a reason that starts with
//!   [`SPLIT_UNDETERMINED_MARK`]. The shadow composition resolves that to an
//!   engine `Deny` (restrictive side).
//!
//! Undetermined shapes (each one is a place where a quote-naive scan would put a
//! separator in the wrong place, or where a hidden command runs):
//! an unclosed quote, ANSI-C / locale quoting (`$'…'`, `$"…"`), a command
//! substitution whose end cannot be found (see `substitution_end`), process
//! substitution (`<(…)`, `>(…)`), a here-document whose delimiter cannot be read or whose body is not
//! terminated, and an UNQUOTED-delimiter here-document whose body contains `$(`
//! or a backtick (the shell would run it).
//!
//! A command substitution `$(…)` / backticks (in or out of double quotes) whose
//! end is found is a KNOWN shape: it is a nested command, copied verbatim into
//! its segment, so separators inside it do not split the enclosing line (main
//! session decision 2026-12-02; the hook-level shellexp ban denies them anyway).
//!
//! A comment is a KNOWN shape: a `#` right after a token boundary (line start,
//! space/tab/newline, one of `;&|()<>`, not backslash-escaped) starts a comment that
//! runs to the newline whatever quotes it holds (user ruling 2026-12-02: a `#`
//! at a word start is a comment), and the next line is its own segment
//! (`cat f # it's` + newline + `sudo x` is two segments). Inside a command
//! substitution a comment with no newline before the end of the line swallows
//! the closing `)`, so the substitution end is not found.
//!
//! A here-document with a readable delimiter and a terminated body is a KNOWN
//! shape: its body is data, not commands, and is dropped from the segments.
//!
//! Does NOT prove: that the segments are what a real shell would parse (no
//! functions / `case` / subshell grouping model; `(cd x; ls)` splits into
//! `(cd x` and `ls)`, which only ever errs toward "not read-only").

use harness_core::verdict::Determination;

/// The word every split-undeterminable reason contains.
pub const SPLIT_UNDETERMINED_MARK: &str = "分割不能";

fn undetermined(why: &str) -> Determination<Vec<String>> {
    Determination::undetermined(format!(
        "{SPLIT_UNDETERMINED_MARK}: cannot tell where the command segments of this line begin and end ({why}); denied (spec 8.1)"
    ))
}

/// A here-document whose body starts after the next newline.
struct PendingHeredoc {
    delimiter: String,
    strip_tabs: bool,
    /// Unquoted delimiter: the shell expands the body (`$(…)` would run).
    expands: bool,
}

/// Reads the here-document delimiter word starting at `j`. Returns the word,
/// whether any part was quoted, and the index after it. `None` when it cannot
/// be read with certainty.
fn read_heredoc_delimiter(chars: &[char], mut j: usize) -> Option<(String, bool, usize)> {
    let mut word = String::new();
    let mut quoted = false;
    while let Some(&c) = chars.get(j) {
        match c {
            '\'' => {
                quoted = true;
                j += 1;
                loop {
                    let &d = chars.get(j)?;
                    j += 1;
                    if d == '\'' {
                        break;
                    }
                    word.push(d);
                }
            }
            '"' => {
                quoted = true;
                j += 1;
                loop {
                    let &d = chars.get(j)?;
                    j += 1;
                    match d {
                        '"' => break,
                        '$' | '`' | '\\' => return None,
                        _ => word.push(d),
                    }
                }
            }
            '\\' => {
                quoted = true;
                word.push(*chars.get(j + 1)?);
                j += 2;
            }
            '$' | '`' | '(' | ')' => return None,
            c if c.is_whitespace() || matches!(c, ';' | '&' | '|' | '<' | '>') => break,
            c => {
                word.push(c);
                j += 1;
            }
        }
    }
    (!word.is_empty()).then_some((word, quoted, j))
}

/// Consumes the pending here-document bodies starting at line start `i`.
/// `Ok(new_index)` when every body is terminated and (for an expanding body)
/// holds no `$(` / backtick; `Err(why)` otherwise.
fn skip_heredoc_bodies(
    chars: &[char],
    mut i: usize,
    pending: &mut Vec<PendingHeredoc>,
) -> Result<usize, &'static str> {
    for h in pending.drain(..) {
        loop {
            if i >= chars.len() {
                return Err("here-document body is not terminated");
            }
            let end = chars[i..]
                .iter()
                .position(|&c| c == '\n')
                .map_or(chars.len(), |p| i + p);
            let line: String = chars[i..end].iter().collect();
            i = if end < chars.len() { end + 1 } else { end };
            let cmp = if h.strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line.as_str()
            };
            if cmp == h.delimiter {
                break;
            }
            if h.expands && (line.contains("$(") || line.contains('`')) {
                return Err("an expanding here-document body contains a command substitution");
            }
        }
    }
    Ok(i)
}

/// True when the pipeline stage being built in `cur` is exactly a bare `node` /
/// `nodejs` word (no arguments yet; a path prefix is allowed), i.e. a following
/// `<(…)` is that program's own input (ruling 2026-12-05).
///
/// The stage start is found by walking `cur` honoring `'…'` / `"…"` quotes and
/// `\` escapes, so an escaped or quoted `|` (`a\|node <(x)`) is not a pipeline
/// separator and the stage is not exactly node. Anything not determinable
/// (unterminated quote, backtick, trailing backslash, quote/escape inside the
/// command word) is `false`, i.e. the old behaviour (Deny).
pub fn node_is_consumer(cur: &str) -> bool {
    let mut stage_start = 0usize;
    let mut single = false;
    let mut double = false;
    let mut chars = cur.char_indices();
    while let Some((i, c)) = chars.next() {
        if single {
            single = c != '\'';
            continue;
        }
        if c == '\\' {
            if chars.next().is_none() {
                return false;
            }
            continue;
        }
        if double {
            double = c != '"';
            continue;
        }
        match c {
            '\'' => single = true,
            '"' => double = true,
            '`' => return false,
            ';' | '&' | '|' | '(' | '\n' => stage_start = i + c.len_utf8(),
            _ => {}
        }
    }
    if single || double {
        return false;
    }
    let stage = cur.get(stage_start..).unwrap_or("").trim();
    if stage.contains(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '\\' | '`')) {
        return false;
    }
    let base = stage.rsplit('/').next().unwrap_or("");
    matches!(base, "node" | "nodejs")
}

/// For a command substitution starting at `start` (a `$(` or a backtick), returns
/// the index just past its closing `)` / backtick, or `None` when that end
/// cannot be found with certainty. The substitution is copied into the segment
/// verbatim: it is a nested command, so a `;` / `|` / `&` inside it is not a
/// separator of the enclosing line (spec 8.1, main-session decision 2026-12-02).
///
/// Uncertain inside `$(…)` (all `None`): an unclosed quote or paren, ANSI-C /
/// locale quoting, `<(…)` / `>(…)`, a here-document `<<`, a `case` word (its `)`
/// closes a pattern, not the substitution) and a `#` comment with no newline.
fn substitution_end(chars: &[char], start: usize) -> Option<usize> {
    if chars[start] == '`' {
        let mut j = start + 1;
        while let Some(&c) = chars.get(j) {
            match c {
                '\\' => j += 2,
                '`' => return Some(j + 1),
                _ => j += 1,
            }
        }
        return None;
    }
    let mut depth = 1usize;
    let mut j = start + 2;
    let mut word = String::new();
    while let Some(&c) = chars.get(j) {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            if word == "case" {
                return None;
            }
            word.clear();
        }
        match c {
            '\\' => {
                j += 2;
                word.clear();
                continue;
            }
            '\'' => {
                j += 1;
                while *chars.get(j)? != '\'' {
                    j += 1;
                }
            }
            '"' => {
                j += 1;
                loop {
                    match *chars.get(j)? {
                        '"' => break,
                        '\\' => j += 1,
                        '$' if chars.get(j + 1) == Some(&'(') => {
                            j = substitution_end(chars, j)? - 1;
                        }
                        '`' => j = substitution_end(chars, j)? - 1,
                        _ => {}
                    }
                    j += 1;
                }
            }
            '`' => {
                j = substitution_end(chars, j)?;
                continue;
            }
            '$' if matches!(chars.get(j + 1), Some('\'' | '"')) => return None,
            '<' | '>' if chars.get(j + 1) == Some(&'(') => return None,
            '<' if chars.get(j + 1) == Some(&'<') => return None,
            '#' if comment_starts_at(chars, j, start + 2) => {
                // A comment runs to the newline; its quotes and parens are text.
                // With no newline it swallows the closing `)`: end not found.
                j += chars[j..].iter().position(|&x| x == '\n')?;
                continue;
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j + 1);
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// Whether the `#` at `at` starts a comment: it is the first char of its region
/// (`floor`) or directly follows a token boundary (space, tab, newline or one of
/// `;&|()<>`) that is not itself backslash-escaped.
fn comment_starts_at(chars: &[char], at: usize, floor: usize) -> bool {
    if at <= floor {
        return true;
    }
    let prev = chars[at - 1];
    if !matches!(
        prev,
        ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>'
    ) {
        return false;
    }
    let backslashes = chars[floor..at - 1]
        .iter()
        .rev()
        .take_while(|&&c| c == '\\')
        .count();
    backslashes % 2 == 0
}

/// Splits `cmd` into list segments. See the module docs.
pub fn split_list(cmd: &str) -> Determination<Vec<String>> {
    let chars: Vec<char> = cmd.chars().collect();
    let mut segs: Vec<String> = Vec::new();
    let mut cur = String::new();
    let (mut in_s, mut in_d) = (false, false);
    let mut pending: Vec<PendingHeredoc> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if in_s {
            cur.push(c);
            if c == '\'' {
                in_s = false;
            }
            i += 1;
            continue;
        }
        if c == '\\' {
            cur.push(c);
            if let Some(n) = next {
                cur.push(n);
            }
            i += 2;
            continue;
        }
        if in_d {
            match c {
                '"' => in_d = false,
                '`' | '$' if c == '`' || next == Some('(') => {
                    let Some(end) = substitution_end(&chars, i) else {
                        return undetermined("command substitution whose end cannot be found");
                    };
                    cur.extend(&chars[i..end]);
                    i = end;
                    continue;
                }
                _ => {}
            }
            cur.push(c);
            i += 1;
            continue;
        }
        match c {
            '\'' => {
                in_s = true;
                cur.push(c);
            }
            '"' => {
                in_d = true;
                cur.push(c);
            }
            '`' => {
                let Some(end) = substitution_end(&chars, i) else {
                    return undetermined("backtick substitution whose end cannot be found");
                };
                cur.extend(&chars[i..end]);
                i = end;
                continue;
            }
            '$' if matches!(next, Some('\'' | '"')) => {
                return undetermined("ANSI-C / locale quoting `$'…'` / `$\"…\"`");
            }
            '$' if next == Some('(') => {
                let Some(end) = substitution_end(&chars, i) else {
                    return undetermined("command substitution whose end cannot be found");
                };
                cur.extend(&chars[i..end]);
                i = end;
                continue;
            }
            // User ruling 2026-12-05 (「nodeやadbも通して」, 「両方常に Allow」): a
            // `<(…)` whose consumer is bare `node` / `nodejs` is one balanced region
            // of the segment, like `$(…)`; its body is still judged as part of the
            // segment. `substitution_end` is `None` (so Undetermined) when the end
            // cannot be found. Any other consumer stays Undetermined.
            '<' if next == Some('(') && node_is_consumer(&cur) => {
                let Some(end) = substitution_end(&chars, i) else {
                    return undetermined("process substitution whose end cannot be found");
                };
                cur.extend(&chars[i..end]);
                i = end;
                continue;
            }
            '<' | '>' if next == Some('(') => {
                return undetermined("process substitution `<(…)` / `>(…)`");
            }
            '(' if next == Some('(') => {
                if let Some(end) = super::segment::arithmetic_group_end(&chars, i, &cur) {
                    cur.extend(&chars[i..=end]);
                    i = end + 1;
                    continue;
                }
                cur.push(c);
            }
            '#' if comment_starts_at(&chars, i, 0) => {
                // A comment runs to the newline; a quote inside it is text.
                let end = chars[i..]
                    .iter()
                    .position(|&x| x == '\n')
                    .map_or(chars.len(), |p| i + p);
                i = end;
                continue;
            }
            '<' if next == Some('<') && chars.get(i + 2) == Some(&'<') => {
                // `<<<` here-string: its word is an ordinary argument, no body.
                cur.extend(&chars[i..i + 3]);
                i += 3;
                continue;
            }
            '<' if next == Some('<') => {
                let mut j = i + 2;
                let strip_tabs = chars.get(j) == Some(&'-');
                if strip_tabs {
                    j += 1;
                }
                while matches!(chars.get(j), Some(' ' | '\t')) {
                    j += 1;
                }
                let Some((delimiter, quoted, after)) = read_heredoc_delimiter(&chars, j) else {
                    return undetermined("here-document delimiter cannot be read");
                };
                cur.extend(&chars[i..after]);
                pending.push(PendingHeredoc {
                    delimiter,
                    strip_tabs,
                    expands: !quoted,
                });
                i = after;
                continue;
            }
            '\n' => {
                if !cur.trim().is_empty() {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.clear();
                i += 1;
                if !pending.is_empty() {
                    match skip_heredoc_bodies(&chars, i, &mut pending) {
                        Ok(after) => i = after,
                        Err(why) => return undetermined(why),
                    }
                }
                continue;
            }
            ';' => {
                if !cur.trim().is_empty() {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            '&' if next == Some('&') => {
                if !cur.trim().is_empty() {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.clear();
                i += 2;
                continue;
            }
            '&' if super::segment::ampersand_is_redirect_operator(&chars, i) => cur.push(c),
            '&' => {
                if !cur.trim().is_empty() {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            '|' if next == Some('|') => {
                if !cur.trim().is_empty() {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.clear();
                i += 2;
                continue;
            }
            '|' if next == Some('&') => {
                // `|&` pipes stderr too: still one pipeline.
                cur.push(c);
                cur.push('&');
                i += 2;
                continue;
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    if in_s || in_d {
        return undetermined("an unclosed quote");
    }
    if !pending.is_empty() {
        return undetermined("here-document body is not terminated");
    }
    if !cur.trim().is_empty() {
        segs.push(cur);
    }
    Determination::known(segs)
}
