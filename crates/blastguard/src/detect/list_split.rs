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
//! substitution (`<(…)`, `>(…)`), a comment that contains a quote character or a
//! backtick, a here-document whose delimiter cannot be read or whose body is not
//! terminated, and an UNQUOTED-delimiter here-document whose body contains `$(`
//! or a backtick (the shell would run it).
//!
//! A command substitution `$(…)` / backticks (in or out of double quotes) whose
//! end is found is a KNOWN shape: it is a nested command, copied verbatim into
//! its segment, so separators inside it do not split the enclosing line (main
//! session decision 2026-12-02; the hook-level shellexp ban denies them anyway).
//!
//! A here-document with a readable delimiter and a terminated body is a KNOWN
//! shape: its body is data, not commands, and is dropped from the segments.
//!
//! Does NOT prove: that the segments are what a real shell would parse (no
//! functions / `case` / subshell grouping model; `(cd x; ls)` splits into
//! `(cd x` and `ls)`, which only ever errs toward "not read-only").

use harness_core::verdict::Determination;

/// The word every split-undeterminable reason contains.
pub(crate) const SPLIT_UNDETERMINED_MARK: &str = "分割不能";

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

/// For a command substitution starting at `start` (a `$(` or a backtick), returns
/// the index just past its closing `)` / backtick, or `None` when that end
/// cannot be found with certainty. The substitution is copied into the segment
/// verbatim: it is a nested command, so a `;` / `|` / `&` inside it is not a
/// separator of the enclosing line (spec 8.1, main-session decision 2026-12-02).
///
/// Uncertain inside `$(…)` (all `None`): an unclosed quote or paren, ANSI-C /
/// locale quoting, `<(…)` / `>(…)`, a here-document `<<`, a `case` word (its `)`
/// closes a pattern, not the substitution) and a `#` comment.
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
            '#' if j == start + 2 || chars[j - 1].is_whitespace() => return None,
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

/// Splits `cmd` into list segments. See the module docs.
pub(crate) fn split_list(cmd: &str) -> Determination<Vec<String>> {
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
            '#' if cur.is_empty()
                || cur.ends_with(|p: char| p.is_whitespace() || matches!(p, '|' | '(')) =>
            {
                let end = chars[i..]
                    .iter()
                    .position(|&x| x == '\n')
                    .map_or(chars.len(), |p| i + p);
                if chars[i..end].iter().any(|&x| matches!(x, '\'' | '"' | '`')) {
                    return undetermined("a comment contains a quote character");
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn known(cmd: &str) -> Vec<String> {
        match split_list(cmd) {
            Determination::Known(v) => v.into_iter().map(|s| s.trim().to_string()).collect(),
            Determination::Undetermined(u) => panic!("{cmd:?}: undetermined: {}", u.as_str()),
        }
    }

    fn undet(cmd: &str) -> String {
        match split_list(cmd) {
            Determination::Known(v) => panic!("{cmd:?}: expected undetermined, got {v:?}"),
            Determination::Undetermined(u) => u.as_str().to_string(),
        }
    }

    #[test]
    fn list_separators_split_and_pipe_does_not() {
        assert_eq!(
            known("a; b\nc && d || e & f"),
            ["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(known("a | b |& c"), ["a | b |& c"]);
        assert_eq!(known("a 2>&1 | b"), ["a 2>&1 | b"]);
        assert_eq!(
            known("echo 'a ; b' \"c && d\" ; e"),
            ["echo 'a ; b' \"c && d\"", "e"]
        );
    }

    #[test]
    fn undeterminable_shapes_carry_the_mark() {
        for cmd in [
            "cat 'a ; ls",
            "echo \"a",
            "cat /etc/hostname # it's\nsudo -n true",
            "cat $'\\'' ; ls",
            "cat $\"x\"",
            "echo $(pwd",
            "echo `pwd",
            "echo $(case x in a) ls;; esac)",
            "echo $(echo 'a)",
            "cat <(ls)",
            "tee >(cat)",
            "cat <<EOF\nbody",
            "cat <<EOF",
            "cat <<$X\nx\n$X",
            "cat <<EOF\n$(rm x)\nEOF",
        ] {
            assert!(undet(cmd).contains(SPLIT_UNDETERMINED_MARK), "{cmd:?}");
        }
    }

    #[test]
    fn command_substitution_is_a_nested_command_not_a_separator() {
        assert_eq!(known("ls $(pwd)"), ["ls $(pwd)"]);
        assert_eq!(known("ls `pwd`"), ["ls `pwd`"]);
        assert_eq!(known("echo \"$(pwd)\"; ls"), ["echo \"$(pwd)\"", "ls"]);
        assert_eq!(
            known("echo $(a; b | c && d) ; e"),
            ["echo $(a; b | c && d)", "e"]
        );
        assert_eq!(known("echo `a; b` ; e"), ["echo `a; b`", "e"]);
        assert_eq!(
            known("echo $(echo $(a ; b)) ; e"),
            ["echo $(echo $(a ; b))", "e"]
        );
        assert_eq!(
            known("echo $(echo ')' \"(\") ; e"),
            ["echo $(echo ')' \"(\")", "e"]
        );
        assert_eq!(known("echo $((1 + 2)); e"), ["echo $((1 + 2))", "e"]);
    }

    #[test]
    fn heredoc_body_is_data_and_a_comment_without_quotes_is_dropped() {
        assert_eq!(known("cat <<'EOF'\nit's data; rm x\nEOF"), ["cat <<'EOF'"]);
        assert_eq!(
            known("cat <<EOF\nit's data\nEOF\nls /tmp"),
            ["cat <<EOF", "ls /tmp"]
        );
        assert_eq!(known("cat <<-'EOF'\n\tx $(y\n\tEOF"), ["cat <<-'EOF'"]);
        assert_eq!(known("cat <<< word; ls"), ["cat <<< word", "ls"]);
        assert_eq!(known("ls /tmp # list it"), ["ls /tmp"]);
        assert_eq!(known("echo a#b $# ${#x}"), ["echo a#b $# ${#x}"]);
    }
}
