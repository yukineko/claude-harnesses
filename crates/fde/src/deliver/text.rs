//! Untrusted text on its way into the three documents (spec fde-deliver R5):
//! (1) redaction, (2) visible control characters, (3) per-format escaping, in
//! that order. Pure string functions; nothing here reads the environment
//! except [`Redactor::new`].

use std::path::Path;

/// The marker that replaces a secret value.
pub const REDACTED: &str = "[REDACTED]";

// ---------------------------------------------------------------- (1) redaction

/// Path and secret redaction. The path list is longest-first so that a target
/// under the home directory becomes `<target>`, not `~/...`.
pub struct Redactor {
    paths: Vec<(String, &'static str)>,
}

impl Redactor {
    pub fn new(root: &Path, state_dir: &Path) -> Self {
        let mut paths: Vec<(String, &'static str)> = Vec::new();
        let mut add = |p: &Path, rep: &'static str| {
            let s = p.to_string_lossy().into_owned();
            if s.len() > 1 {
                paths.push((s, rep));
            }
            if let Ok(c) = std::fs::canonicalize(p) {
                let s = c.to_string_lossy().into_owned();
                if s.len() > 1 {
                    paths.push((s, rep));
                }
            }
        };
        add(root, "<target>");
        add(state_dir, "<fde-state>");
        if let Some(h) = std::env::var_os("HOME") {
            let h = std::path::PathBuf::from(h);
            if h.is_absolute() {
                add(&h, "~");
            }
        }
        let h = harness_core::config::home();
        if h.is_absolute() && h != Path::new(harness_core::config::UNDETERMINED_HOME) {
            add(&h, "~");
        }
        paths.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
        paths.dedup();
        Redactor { paths }
    }

    /// Paths (home, target root, state dir, `/Users/<name>`, `/home/<name>`).
    fn paths(&self, s: &str) -> String {
        let mut t = s.to_owned();
        for (needle, rep) in &self.paths {
            t = replace_path(&t, needle, rep);
        }
        t = replace_user_dirs(&t, "/Users/");
        replace_user_dirs(&t, "/home/")
    }

    /// A spec sentence: paths and the fixed-shape secrets (A6 format 1).
    pub fn sentence(&self, s: &str) -> String {
        shapes(&self.paths(s)).0
    }

    /// A test command: a sentence plus the key-name rule (A6 format 2). The
    /// flag says that a secret value was replaced.
    pub fn command(&self, s: &str) -> (String, bool) {
        let (a, f1) = shapes(&self.paths(s));
        let (b, f2) = key_names(&a);
        (b, f1 || f2)
    }
}

fn path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn replace_path(s: &str, needle: &str, rep: &str) -> String {
    if needle.is_empty() {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(needle) {
        let end = i + needle.len();
        let (head, tail) = rest.split_at(end);
        let whole = !tail.chars().next().is_some_and(path_char);
        out.push_str(head.get(..i).unwrap_or(""));
        out.push_str(if whole { rep } else { needle });
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// `/Users/<name>` and `/home/<name>` become `~` (the name is the run up to
/// a `/`, a space or a quote).
fn replace_user_dirs(s: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(prefix) {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let after = tail.get(prefix.len()..).unwrap_or("");
        let name_len: usize = after
            .chars()
            .take_while(|c| !(c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`')))
            .map(char::len_utf8)
            .sum();
        if name_len == 0 {
            out.push_str(prefix);
            rest = after;
        } else {
            out.push('~');
            rest = after.get(name_len..).unwrap_or("");
        }
    }
    out.push_str(rest);
    out
}

fn run_len(b: &[u8], from: usize, ok: impl Fn(u8) -> bool) -> usize {
    b.get(from..)
        .map_or(0, |t| t.iter().take_while(|c| ok(**c)).count())
}

fn upper_digit(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}
fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}
fn alnum_us(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}
fn alnum_us_dash(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}
fn alnum_dash(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-'
}

/// The byte range to replace when a fixed-shape secret (A6 format 1) starts at
/// `i`. A value longer than the minimum is replaced whole.
fn secret_at(b: &[u8], i: usize) -> Option<(usize, usize)> {
    let at = |p: &[u8]| b.get(i..).is_some_and(|t| t.starts_with(p));
    let with_run = |plen: usize, min: usize, ok: fn(u8) -> bool| {
        let n = run_len(b, i + plen, ok);
        (n >= min).then_some((i, i + plen + n))
    };
    if at(b"AKIA") {
        if let Some(r) = with_run(4, 16, upper_digit) {
            return Some(r);
        }
    }
    if at(b"gh")
        && matches!(b.get(i + 2), Some(b'p' | b'o' | b'u' | b's' | b'r'))
        && at_us(b, i + 3)
    {
        if let Some(r) = with_run(4, 36, alnum) {
            return Some(r);
        }
    }
    if at(b"github_pat_") {
        if let Some(r) = with_run(11, 22, alnum_us) {
            return Some(r);
        }
    }
    if at(b"sk-") {
        if let Some(r) = with_run(3, 20, alnum_us_dash) {
            return Some(r);
        }
    }
    if at(b"xox")
        && matches!(b.get(i + 3), Some(b'a' | b'b' | b'p' | b'r'))
        && b.get(i + 4) == Some(&b'-')
    {
        if let Some(r) = with_run(5, 10, alnum_dash) {
            return Some(r);
        }
    }
    if at(b"eyJ") {
        let mut j = i + 3;
        for sep in [true, true, false] {
            let n = run_len(b, j, alnum_us_dash);
            if n == 0 {
                return None;
            }
            j += n;
            if sep {
                if b.get(j) != Some(&b'.') {
                    return None;
                }
                j += 1;
            }
        }
        return Some((i, j));
    }
    if at(b"-----BEGIN ") {
        return pem_at(b, i);
    }
    if at(b"://") {
        return url_password_at(b, i + 3);
    }
    None
}

fn at_us(b: &[u8], i: usize) -> bool {
    b.get(i) == Some(&b'_')
}

/// `-----BEGIN [A-Z ]*PRIVATE KEY-----` up to the end of the `-----END` line
/// marker; without an END marker, up to the end of the text.
fn pem_at(b: &[u8], i: usize) -> Option<(usize, usize)> {
    let start = i + 11;
    let n = run_len(b, start, |c| c.is_ascii_uppercase() || c == b' ');
    let label = b.get(start..start + n)?;
    if !label.ends_with(b"PRIVATE KEY") || b.get(start + n..start + n + 5) != Some(b"-----") {
        return None;
    }
    let body = start + n + 5;
    let tail = b.get(body..)?;
    let end = match find(tail, b"-----END ") {
        Some(e) => {
            let after = body + e + 9;
            match find(b.get(after..)?, b"-----") {
                Some(d) => after + d + 5,
                None => b.len(),
            }
        }
        None => b.len(),
    };
    Some((i, end))
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// `://user:PASSWORD@`: the password.
fn url_password_at(b: &[u8], from: usize) -> Option<(usize, usize)> {
    let stop =
        |c: u8| matches!(c, b'/' | b'@' | b':' | b'?' | b'\'' | b'"') || c.is_ascii_whitespace();
    let user = run_len(b, from, |c| !stop(c));
    let colon = from + user;
    if user == 0 || b.get(colon) != Some(&b':') {
        return None;
    }
    let pw = run_len(b, colon + 1, |c| {
        !(matches!(c, b'@' | b'/' | b'\'' | b'"') || c.is_ascii_whitespace())
    });
    let at = colon + 1 + pw;
    (pw > 0 && b.get(at) == Some(&b'@')).then_some((colon + 1, at))
}

/// A6 format 1 over `s`: each fixed-shape secret becomes `[REDACTED]`.
fn shapes(s: &str) -> (String, bool) {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let (mut last, mut i, mut hit) = (0usize, 0usize, false);
    while i < b.len() {
        match secret_at(b, i) {
            Some((from, to)) if to > from && s.is_char_boundary(from) && s.is_char_boundary(to) => {
                out.push_str(s.get(last..from).unwrap_or(""));
                out.push_str(REDACTED);
                last = to;
                i = to;
                hit = true;
            }
            _ => i += 1,
        }
    }
    out.push_str(s.get(last..).unwrap_or(""));
    (out, hit)
}

const SECRET_NAMES: [&str; 10] = [
    "secret",
    "token",
    "passwd",
    "password",
    "passphrase",
    "api_key",
    "api-key",
    "apikey",
    "credential",
    "authorization",
];

fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|k| n.contains(k))
        || n.contains("private_key")
        || n.contains("private-key")
        || n.contains("privatekey")
}

/// End of the value that starts at `from`: a quoted value up to its closing
/// quote (the quotes stay), anything else up to whitespace (trailing quotes
/// stay). Returns `(value_start, value_end)`.
fn value_range(s: &str, from: usize) -> (usize, usize) {
    let rest = s.get(from..).unwrap_or("");
    let q = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
    if let Some(q) = q {
        let inner = from + 1;
        let close = s.get(inner..).and_then(|t| t.find(q));
        return (inner, close.map_or(s.len(), |c| inner + c));
    }
    let n: usize = rest
        .chars()
        .take_while(|c| !c.is_whitespace())
        .map(char::len_utf8)
        .sum();
    let end = from + n;
    let trimmed = s
        .get(from..end)
        .unwrap_or("")
        .trim_end_matches(['"', '\'', ')', ';']);
    (from, from + trimmed.len())
}

fn skip_ws(s: &str, from: usize) -> usize {
    from + s
        .get(from..)
        .unwrap_or("")
        .chars()
        .take_while(|c| c.is_whitespace())
        .map(char::len_utf8)
        .sum::<usize>()
}

/// A6 format 2 over a test command: the value of `--NAME VALUE`,
/// `--NAME=VALUE`, `NAME=VALUE` and `NAME: VALUE` where NAME holds a secret
/// word. The name stays.
fn key_names(s: &str) -> (String, bool) {
    let mut out = String::with_capacity(s.len());
    let (mut p, mut hit) = (0usize, false);
    while p < s.len() {
        let t = skip_ws(s, p);
        out.push_str(s.get(p..t).unwrap_or(""));
        let rest = s.get(t..).unwrap_or("");
        let tlen: usize = rest
            .chars()
            .take_while(|c| !c.is_whitespace())
            .map(char::len_utf8)
            .sum();
        if tlen == 0 {
            p = t;
            break;
        }
        let e = t + tlen;
        let token = s.get(t..e).unwrap_or("");
        let core = token.trim_start_matches(['-', '"', '\'', '(']);
        let skipped = token.len() - core.len();
        let mut replace: Option<(usize, usize)> = None;
        if let Some(eq) = core.find('=') {
            let name = core.get(..eq).unwrap_or("");
            if secret_name(name) {
                let vs = t + skipped + eq + 1;
                // `'NAME='` : the quote after `=` closes the word that the
                // leading quote opened, so the value is empty.
                let closes = s.get(vs..).and_then(|r| r.chars().next()).is_some_and(|q| {
                    matches!(q, '"' | '\'') && token.get(..skipped).unwrap_or("").contains(q)
                });
                if !closes {
                    replace = Some(value_range(s, vs));
                }
            }
        } else if let Some(name) = core.strip_suffix(':') {
            if secret_name(name) {
                let mut v = skip_ws(s, e);
                let (vs, ve) = value_range(s, v);
                let word = s.get(vs..ve).unwrap_or("");
                if matches!(
                    word.to_ascii_lowercase().as_str(),
                    "bearer" | "basic" | "token"
                ) {
                    v = skip_ws(s, ve);
                    replace = Some(value_range(s, v));
                } else {
                    replace = Some((vs, ve));
                }
            }
        } else if token.starts_with("--") && secret_name(core) {
            let v = skip_ws(s, e);
            let next = s.get(v..).unwrap_or("");
            if !next.is_empty() && !next.starts_with("--") {
                replace = Some(value_range(s, v));
            }
        }
        match replace {
            Some((vs, ve)) if ve > vs => {
                out.push_str(s.get(t..vs).unwrap_or(""));
                out.push_str(REDACTED);
                hit = true;
                p = ve;
            }
            _ => {
                out.push_str(token);
                p = e;
            }
        }
    }
    out.push_str(s.get(p..).unwrap_or(""));
    (out, hit)
}

// ---------------------------------------------------------------- (2) controls

fn is_control(c: char) -> bool {
    let u = c as u32;
    u < 0x20
        || u == 0x7f
        || (0x80..=0x9f).contains(&u)
        || u == 0x2028
        || u == 0x2029
        || (0x200b..=0x200f).contains(&u)
        || (0x202a..=0x202e).contains(&u)
        || (0x2066..=0x2069).contains(&u)
        || u == 0xfeff
}

fn visible(s: &str, keep: &[char]) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if is_control(c) && !keep.contains(&c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------- (3) escaping

/// One CSV cell: controls visible (LF, CR and TAB stay), a formula guard,
/// then quoted with `"` doubled.
pub fn csv_cell(s: &str) -> String {
    let v = visible(s, &['\n', '\r', '\t']);
    let first = v.trim_start_matches(' ').chars().next();
    let guarded = if matches!(first, Some('=' | '+' | '-' | '@' | '\t' | '\r')) {
        format!("'{v}")
    } else {
        v
    };
    format!("\"{}\"", guarded.replace('"', "\"\""))
}

/// Data in Markdown: always a code span, never raw text. Line breaks become
/// one space, other controls are made visible, the fence is one backtick
/// longer than the longest run inside, padded with a space.
pub fn md_span(s: &str) -> String {
    let flat = s.replace("\r\n", " ").replace('\n', " ");
    let t = visible(&flat, &[]);
    let (mut longest, mut run) = (0usize, 0usize);
    for c in t.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    format!("{fence} {t} {fence}")
}

/// [`md_span`] for a table cell: a `|` is escaped.
pub fn md_cell(s: &str) -> String {
    md_span(s).replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_replace_the_whole_value() {
        let (s, hit) = shapes("echo AKIAABCDEFGHIJKLMNOP and sk-abcdefghijklmnopqrstuv0123");
        assert_eq!(s, "echo [REDACTED] and [REDACTED]");
        assert!(hit);
        let (s, _) = shapes("git clone https://alice:pw@host.example/r.git");
        assert_eq!(s, "git clone https://alice:[REDACTED]@host.example/r.git");
    }

    #[test]
    fn key_names_keep_the_name_and_skip_lookalikes() {
        let (s, hit) = key_names("curl --token abc API_KEY=xyz auth=1 author=b test_value=1");
        assert_eq!(
            s,
            "curl --token [REDACTED] API_KEY=[REDACTED] auth=1 author=b test_value=1"
        );
        assert!(hit);
        let (s, _) = key_names("echo Authorization: Bearer abc");
        assert_eq!(s, "echo Authorization: Bearer [REDACTED]");
    }

    #[test]
    fn an_empty_quoted_assignment_does_not_swallow_the_rest() {
        let (s, hit) = key_names("grep -rn 'API_TOKEN=' src; test $? -eq 1");
        assert_eq!(s, "grep -rn 'API_TOKEN=' src; test $? -eq 1");
        assert!(!hit);
        let (s, hit) = key_names("sh -c 'API_TOKEN=abc make'");
        assert_eq!(s, "sh -c 'API_TOKEN=[REDACTED] make'");
        assert!(hit);
    }

    #[test]
    fn md_span_fences_longer_than_inner_backticks() {
        assert_eq!(md_span("a```b"), "```` a```b ````");
        assert_eq!(md_span("a\nb"), "` a b `");
    }

    #[test]
    fn csv_cell_guards_formulas_and_keeps_text() {
        assert_eq!(csv_cell("=1+1"), "\"'=1+1\"");
        assert_eq!(csv_cell("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_cell("-1"), "\"'-1\"");
    }
}
