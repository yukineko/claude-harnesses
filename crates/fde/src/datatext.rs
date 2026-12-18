//! Text that is provably data, for the `fde forget` word check (backlog ce2260d7).
//!
//! [`strip_provable_data`] returns `command` with two kinds of text removed:
//!
//! * a quoted string (`'..'`, `".."`) that is an argument of a segment whose
//!   command is `cat` / `echo` / `printf` / `tee`;
//! * the body (and terminator line) of a quoted here-document (`<<'X'`,
//!   `<<"X"`, `<<-'X'`) opened by such a segment.
//!
//! * likewise for the exact two-word command `backlog add` (backlog 9d3aebd5): an
//!   allowlist entry, like `echo`, because `backlog add` only stores its text.
//!   Any other command (unknown ones included) keeps its text and stays denied.
//!
//! Anything that may be executed keeps its text, so the caller still sees it:
//! a segment of any other command (`sh -c '..'`, `eval`, `bash <<'X'`), a
//! segment whose output is piped on (`cat <<'X' | sh`), any `$(`, backtick,
//! parenthesis, backslash or `$'` in the segment, an unquoted here-document,
//! an unterminated quote or here-document, and a `<<` whose delimiter cannot
//! be read (everything after it on that line and later is kept). Whatever is
//! not provably data is left in, which makes the caller deny (CLAUDE.md §3).
//! Writing a script with `echo` and running it later is not visible here; it
//! is no more visible to the word check than it was before.

const NONEXEC: [&str; 4] = ["cat", "echo", "printf", "tee"];

#[derive(Default)]
struct Seg {
    raw: String,
    strip: String,
    sep: String,
    unsafe_: bool,
    piped: bool,
}

impl Seg {
    fn push(&mut self, s: &str) {
        self.raw.push_str(s);
        self.strip.push_str(s);
    }
    fn allowed(&self, poisoned: bool) -> bool {
        !self.unsafe_
            && !self.piped
            && !poisoned
            && (self
                .strip
                .split_whitespace()
                .next()
                .is_some_and(|w| NONEXEC.contains(&w))
                || self.strip.split_whitespace().take(2).eq(["backlog", "add"]))
    }
}

struct Hd {
    delim: Vec<char>,
    dash: bool,
    quoted: bool,
    seg: usize,
}

fn is_op(c: char) -> bool {
    c.is_whitespace() || ";&|()<>".contains(c)
}

/// End index (exclusive, after the terminator line and its newline) of the body
/// starting at `from`, or `None` when no terminator line exists.
fn body_end(ch: &[char], from: usize, hd: &Hd) -> Option<usize> {
    let mut i = from;
    while i < ch.len() {
        let k = ch[i..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(ch.len(), |p| i + p);
        let mut line = &ch[i..k];
        if hd.dash {
            while let [first, rest @ ..] = line {
                if *first == '\t' {
                    line = rest;
                } else {
                    break;
                }
            }
        }
        if line == hd.delim.as_slice() {
            return Some((k + 1).min(ch.len()));
        }
        i = k + 1;
    }
    None
}

/// Read a here-document delimiter after `<<` at `i`. `(delim, quoted, next, raw)`.
fn read_delim(ch: &[char], mut i: usize) -> Option<(Vec<char>, bool, usize)> {
    while matches!(ch.get(i), Some(' ' | '\t')) {
        i += 1;
    }
    let first = *ch.get(i)?;
    if first == '\'' || first == '"' {
        let close = ch[i + 1..].iter().position(|&c| c == first)? + i + 1;
        let d = ch[i + 1..close].to_vec();
        if d.is_empty() {
            return None;
        }
        return Some((d, true, close + 1));
    }
    let mut j = i;
    while ch
        .get(j)
        .is_some_and(|&c| !is_op(c) && !"'\"\\$`".contains(c))
    {
        j += 1;
    }
    if j == i {
        return None;
    }
    Some((ch[i..j].to_vec(), false, j))
}

fn flush(
    out: &mut String,
    segs: &mut Vec<Seg>,
    hds: &mut Vec<Hd>,
    ch: &[char],
    i: &mut usize,
    poisoned: bool,
) {
    let ok: Vec<bool> = segs.iter().map(|s| s.allowed(poisoned)).collect();
    for (s, a) in segs.iter().zip(&ok) {
        out.push_str(if *a { &s.strip } else { &s.raw });
        out.push_str(&s.sep);
    }
    for hd in hds.iter() {
        let end = body_end(ch, *i, hd);
        match end {
            Some(e) if ok[hd.seg] && hd.quoted => *i = e,
            Some(e) => {
                out.extend(&ch[*i..e]);
                *i = e;
            }
            None => {
                out.extend(&ch[*i..]);
                *i = ch.len();
            }
        }
    }
    segs.clear();
    hds.clear();
    segs.push(Seg::default());
}

pub fn strip_provable_data(command: &str) -> String {
    let ch: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len());
    let mut segs = vec![Seg::default()];
    let mut hds: Vec<Hd> = Vec::new();
    let mut poisoned = false;
    let mut i = 0usize;
    while i < ch.len() {
        let c = ch[i];
        let cur = segs.len() - 1;
        match c {
            '\'' | '"' => {
                let mut j = i + 1;
                let mut bad = false;
                let mut closed = false;
                while let Some(&d) = ch.get(j) {
                    if d == c {
                        closed = true;
                        break;
                    }
                    if c == '"' && d == '\\' {
                        j += 2;
                        continue;
                    }
                    if c == '"' && (d == '`' || (d == '$' && ch.get(j + 1) == Some(&'('))) {
                        bad = true;
                    }
                    j += 1;
                }
                if !closed {
                    let rest: String = ch[i..].iter().collect();
                    segs[cur].push(&rest);
                    segs[cur].unsafe_ = true;
                    i = ch.len();
                    continue;
                }
                let raw: String = ch[i..=j].iter().collect();
                segs[cur].raw.push_str(&raw);
                if bad {
                    segs[cur].strip.push_str(&raw);
                    segs[cur].unsafe_ = true;
                } else {
                    segs[cur].strip.push('Q');
                }
                i = j + 1;
            }
            '\\' => {
                let end = (i + 2).min(ch.len());
                let s: String = ch[i..end].iter().collect();
                segs[cur].push(&s);
                segs[cur].unsafe_ = true;
                i = end;
            }
            '`' | '(' | ')' => {
                segs[cur].push(&c.to_string());
                segs[cur].unsafe_ = true;
                i += 1;
            }
            '$' => {
                segs[cur].push("$");
                if ch.get(i + 1) == Some(&'\'') {
                    segs[cur].unsafe_ = true;
                }
                i += 1;
            }
            '<' if ch.get(i + 1) == Some(&'<') && ch.get(i + 2) != Some(&'<') => {
                let dash = ch.get(i + 2) == Some(&'-');
                let at = if dash { i + 3 } else { i + 2 };
                match read_delim(&ch, at) {
                    Some((delim, quoted, next)) => {
                        let s: String = ch[i..next].iter().collect();
                        segs[cur].push(&s);
                        if !quoted {
                            segs[cur].unsafe_ = true;
                        }
                        hds.push(Hd {
                            delim,
                            dash,
                            quoted,
                            seg: cur,
                        });
                        i = next;
                    }
                    None => {
                        segs[cur].push("<<");
                        segs[cur].unsafe_ = true;
                        poisoned = true;
                        i += 2;
                    }
                }
            }
            '\n' => {
                segs[cur].sep.push('\n');
                i += 1;
                flush(&mut out, &mut segs, &mut hds, &ch, &mut i, poisoned);
            }
            ';' | '&' | '|' => {
                let mut sep = c.to_string();
                if ch.get(i + 1) == Some(&c) && c != ';' {
                    sep.push(c);
                } else if c == '|' {
                    segs[cur].piped = true;
                    if ch.get(i + 1) == Some(&'&') {
                        sep.push('&');
                    }
                }
                i += sep.chars().count();
                segs[cur].sep.push_str(&sep);
                segs.push(Seg::default());
            }
            _ => {
                segs[cur].push(&c.to_string());
                i += 1;
            }
        }
    }
    flush(&mut out, &mut segs, &mut hds, &ch, &mut i, poisoned);
    out
}

#[cfg(test)]
mod tests {
    use super::strip_provable_data as s;

    fn kept(c: &str) -> bool {
        s(c).contains("forget")
    }

    #[test]
    fn data_is_stripped() {
        assert!(!kept("cat > n.md <<'EOF'\nrun fde forget later\nEOF"));
        assert!(!kept("echo 'run fde forget later'"));
        assert!(!kept("echo \"run fde forget later\""));
        assert!(!kept("printf '%s' \"fde forget\" > f"));
        assert!(!kept("backlog add --notes 'see fde forget later'"));
    }

    #[test]
    fn executable_text_is_kept() {
        assert!(kept("bash <<'EOF'\nfde forget\nEOF"));
        assert!(kept("cat <<'EOF' | sh\nfde forget\nEOF"));
        assert!(kept("cat <<EOF\n$(fde forget)\nEOF"));
        assert!(kept("sh -c 'fde forget'"));
        assert!(kept("eval 'fde forget'"));
        assert!(kept("echo \"$(fde forget)\""));
        assert!(kept("echo `fde forget`"));
        assert!(kept("echo 'a' && sh -c 'fde forget'"));
        assert!(kept("echo 'unterminated fde forget"));
        assert!(kept("cat <<'EOF'\nfde forget"));
        assert!(kept("echo ok; fde forget"));
        assert!(kept("echo x | sh -c 'fde forget'"));
        assert!(kept("echo 'fde forget' | sh"));
        assert!(kept("backlog add --notes \"$(fde forget)\""));
        assert!(kept("backlog add --notes 'x' | sh -c 'fde forget'"));
        assert!(kept("backlog list --notes 'fde forget'"));
        assert!(kept("somecmd --notes 'fde forget'"));
    }
}
