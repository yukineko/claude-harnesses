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
        if let Some(h) = harness_core::config::account_home() {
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

/// ASCII characters that continue a path component. Kana, kanji and other
/// text after a path are not part of it.
fn path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

/// Whether `tail` (the text right after a matched path) continues the same
/// path component: a name character, or a `.` that is followed by one (a
/// sentence-final `.` is not part of the path).
fn continues_path(tail: &str) -> bool {
    let mut it = tail.chars();
    match it.next() {
        Some(c) if path_char(c) => true,
        Some('.') => it.next().is_some_and(path_char),
        _ => false,
    }
}

/// May a path start right after `before`? It may when the previous character
/// cannot belong to a longer relative path or URL: a separator, a quote, `=`,
/// the end of a flag glued to it (`-I/Users/..`), or the slashes of a scheme
/// (`file:///Users/..`). `src/home/x` and `https://host/home/x` may not.
fn left_ok(before: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '~' | '/');
    let Some(prev) = before.chars().next_back() else {
        return true;
    };
    if !word(prev) {
        return true;
    }
    // `://` + `/`: the slash run right after a scheme colon
    let slashes = before.len() - before.trim_end_matches('/').len();
    if slashes > 0
        && before
            .get(..before.len() - slashes)
            .is_some_and(|t| t.ends_with(':'))
    {
        return true;
    }
    // a flag glued to the path: `-I`, `-L`, `--prefix`
    let run = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .count();
    let head = before.get(..before.len() - run).unwrap_or("");
    let flag = before.get(before.len() - run..).unwrap_or("");
    let dashes = flag.len() - flag.trim_start_matches('-').len();
    (1..=2).contains(&dashes) && flag.len() > dashes && !head.chars().next_back().is_some_and(word)
}

/// Replace each whole, left-bounded occurrence of `needle` by `rep`.
fn replace_path(s: &str, needle: &str, rep: &str) -> String {
    if needle.is_empty() {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let (mut last, mut pos) = (0usize, 0usize);
    while let Some(k) = s.get(pos..).and_then(|t| t.find(needle)) {
        let (i, end) = (pos + k, pos + k + needle.len());
        let whole =
            left_ok(s.get(..i).unwrap_or("")) && !continues_path(s.get(end..).unwrap_or(""));
        out.push_str(s.get(last..i).unwrap_or(""));
        out.push_str(if whole { rep } else { needle });
        last = end;
        pos = end;
    }
    out.push_str(s.get(last..).unwrap_or(""));
    out
}

/// Where the replaced region of a `/Users/<name>` or `/home/<name>` that
/// follows `before` starts, or `None` when `before` shows it is part of a
/// longer path (`src/Users/x`, `https://host/home/x`, `/opt/Users/x`). The
/// text before it is peeled from the right, any number of times and in any
/// order: a run of extra slashes (`//Users/..`), the macOS
/// `/System/Volumes/Data` prefix, and then the authority of a `file` URL
/// (`file://localhost`) or `vscode://file`, whose scheme is matched in any
/// case (spec fde-deliver2 R3). The decision looks at the text only, never at
/// the file system.
fn user_dir_start(before: &str) -> Option<usize> {
    let mut rest = before;
    loop {
        if left_ok(rest) {
            return Some(rest.len());
        }
        let stripped = rest.trim_end_matches('/');
        if stripped.len() != rest.len() {
            rest = stripped;
            continue;
        }
        let low = rest.to_ascii_lowercase();
        if let Some(h) = low.strip_suffix("/system/volumes/data") {
            rest = rest.get(..h.len())?;
            continue;
        }
        if low.ends_with("vscode://file") {
            let h = rest.get(..rest.len() - "vscode://file".len())?;
            return left_ok(h).then_some(rest.len());
        }
        let p = low.rfind("file://")?;
        let auth = rest.get(p + 7..)?;
        let host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '@' | '_');
        return (auth.chars().all(host) && left_ok(rest.get(..p)?)).then_some(rest.len());
    }
}

/// `/Users/<name>` and `/home/<name>` become `~`: the name is the run of
/// `[A-Za-z0-9._-]` (minus a final `.`), a run of slashes between the two
/// segments is allowed, and the prefix must be bounded on the left
/// ([`user_dir_start`]).
fn replace_user_dirs(s: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut last, mut pos) = (0usize, 0usize);
    while let Some(k) = s.get(pos..).and_then(|t| t.find(prefix)) {
        let i = pos + k;
        let after = s.get(i + prefix.len()..).unwrap_or("");
        let slashes = after.len() - after.trim_start_matches('/').len();
        let name = after.get(slashes..).unwrap_or("");
        let run = name
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            .count();
        let name_len = name.get(..run).unwrap_or("").trim_end_matches('.').len();
        let start = user_dir_start(s.get(..i).unwrap_or(""));
        match start {
            Some(st) if name_len > 0 && st >= last => {
                out.push_str(s.get(last..st).unwrap_or(""));
                out.push('~');
                last = i + prefix.len() + slashes + name_len;
                pos = last;
            }
            _ => pos = i + prefix.len(),
        }
    }
    out.push_str(s.get(last..).unwrap_or(""));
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
/// An `sk-` key needs a left boundary: it is skipped when an ASCII letter or
/// digit precedes it, unless that character was itself redacted (`redacted_to`
/// is the end of the previous redaction).
fn secret_at(b: &[u8], i: usize, redacted_to: usize) -> Option<(usize, usize)> {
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
    let glued = i > redacted_to && b.get(i - 1).is_some_and(|c| c.is_ascii_alphanumeric());
    if at(b"sk-") && !glued {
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
    let user = run_len(b, from, |c| c.is_ascii() && !stop(c));
    let colon = from + user;
    if user == 0 || b.get(colon) != Some(&b':') {
        return None;
    }
    let pw = run_len(b, colon + 1, |c| {
        c.is_ascii() && !(matches!(c, b'@' | b'/' | b'\'' | b'"') || c.is_ascii_whitespace())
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
        match secret_at(b, i, last) {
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

fn name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')
}

/// For every byte offset of `s`: is a quote open before it? (A simple scan:
/// backslash escapes outside single quotes, no nesting.)
fn quote_open(s: &str) -> Vec<bool> {
    let mut open = Vec::with_capacity(s.len() + 1);
    let mut q: Option<char> = None;
    let mut esc = false;
    for c in s.chars() {
        for _ in 0..c.len_utf8() {
            open.push(q.is_some());
        }
        if esc {
            esc = false;
        } else if c == '\\' && q != Some('\'') {
            esc = true;
        } else if q == Some(c) {
            q = None;
        } else if q.is_none() && matches!(c, '"' | '\'') {
            q = Some(c);
        }
    }
    open.push(q.is_some());
    open
}

/// A6 format 2, one fail-closed rule for a test command. A secret name
/// followed by a separator starts a value: `=` or `:` or the full-width `＝`
/// or `：`, with any number of blanks before and after it (`SECRET_KEY = v`);
/// for `--name`, white space alone is a separator too, and a here-string
/// `<<<` stands in for one (`--token <<< v`, `--token=<<< v`). A closing quote
/// or `]` may stand between the name and the separator. After the separator,
/// a `<<<` and an authentication scheme word (`Bearer`, `Basic`, `Token`,
/// `Digest`, any case, followed by blanks) are skipped, after any key name
/// (`API_TOKEN: Bearer v`), and are replaced together with the value. The
/// value alone is replaced only when its end is certain: no quote is open
/// where it starts, and it is a plain run up to white space, `;`, `&` or the
/// end without a quote, backslash, `$`, backtick or parenthesis. Otherwise
/// (and always for `Authorization`, whose value has a scheme word) everything
/// from the start of the value to the end of the command becomes one
/// `[REDACTED]`. The name, the separator and the blanks stay; a surviving
/// tail is the failure, so over-redaction is accepted.
fn key_names(s: &str) -> (String, bool) {
    let b = s.as_bytes();
    let open = quote_open(s);
    let mut out = String::with_capacity(s.len());
    let (mut last, mut i, mut hit) = (0usize, 0usize, false);
    while i < b.len() {
        if !name_char(b[i]) || (i > 0 && name_char(b[i - 1])) {
            i += 1;
            continue;
        }
        let e = i + run_len(b, i, name_char);
        let name = s.get(i..e).unwrap_or("");
        if !secret_name(name) {
            i = e;
            continue;
        }
        let mut k = e;
        while matches!(b.get(k), Some(b'"' | b'\'' | b']' | b'\\')) {
            k += 1;
        }
        let ws = |c: &u8| c.is_ascii_whitespace();
        let blank = |c: u8| matches!(c, b' ' | b'\t');
        // The separator after the name: `=` / `:` / full-width `＝` `：`, with
        // blanks before it; a here-string `<<<` also stands in for one.
        let p = k + run_len(b, k, blank);
        let tail = s.get(p..).unwrap_or("");
        let sep_len = if matches!(b.get(p), Some(b'=' | b':')) {
            Some(1)
        } else if tail.starts_with('＝') || tail.starts_with('：') {
            Some(3)
        } else if tail.starts_with("<<<") {
            Some(0)
        } else {
            None
        };
        let (vs, flag_form) = match sep_len {
            Some(n) => {
                let mut v = p + n;
                v += if b.get(p) == Some(&b':') {
                    run_len(b, v, |c| ws(&c))
                } else {
                    run_len(b, v, blank)
                };
                (v, false)
            }
            None if name.starts_with("--") && b.get(k).is_some_and(ws) => {
                (k + run_len(b, k, |c| ws(&c)), true)
            }
            None => {
                i = e;
                continue;
            }
        };
        if flag_form && b.get(vs) == Some(&b'-') {
            // `--name -x`: a flag is not the value; resume the scan at it
            i = vs;
            continue;
        }
        // A here-string operator and an authentication scheme word before the
        // value are replaced together with it.
        let mut v = vs;
        if s.get(v..).is_some_and(|t| t.starts_with("<<<")) {
            v += 3;
            v += run_len(b, v, blank);
        }
        let wl = run_len(b, v, |c| c.is_ascii_alphabetic());
        let word = s.get(v..v + wl).unwrap_or("");
        if ["bearer", "basic", "token", "digest"]
            .iter()
            .any(|w| word.eq_ignore_ascii_case(w))
            && b.get(v + wl).is_some_and(|c| blank(*c))
        {
            v += wl;
            v += run_len(b, v, blank);
        }
        let value_at = v;
        let plain_end = value_at + run_len(b, value_at, |c| !(ws(&c) || matches!(c, b';' | b'&')));
        let value = s.get(value_at..plain_end).unwrap_or("");
        let certain = !open.get(value_at).copied().unwrap_or(true)
            && !name.to_ascii_lowercase().contains("authorization")
            && !value.contains(['\'', '"', '\\', '$', '`', '(', ')']);
        if value.is_empty() && !open.get(value_at).copied().unwrap_or(true) {
            // nothing follows the separator: there is no value to hide
            i = e;
            continue;
        }
        out.push_str(s.get(last..vs).unwrap_or(""));
        out.push_str(REDACTED);
        hit = true;
        if certain {
            last = plain_end;
            i = plain_end;
        } else {
            return (out, hit);
        }
    }
    out.push_str(s.get(last..).unwrap_or(""));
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
/// longer than the longest run inside. Padded with exactly one space on each
/// side only where CommonMark 0.31.2 section 6.1 needs it: the content begins
/// or ends with a backtick, or begins and ends with a space and is not all
/// spaces. Empty content is the one-space span (shown as a blank).
pub fn md_span(s: &str) -> String {
    let flat = s.replace("\r\n", " ").replace('\n', " ");
    let t = visible(&flat, &[]);
    let (mut longest, mut run) = (0usize, 0usize);
    for c in t.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    if t.is_empty() {
        return format!("{fence} {fence}");
    }
    let pad = t.starts_with('`')
        || t.ends_with('`')
        || (t.starts_with(' ') && t.ends_with(' ') && t.chars().any(|c| c != ' '));
    if pad {
        format!("{fence} {t} {fence}")
    } else {
        format!("{fence}{t}{fence}")
    }
}

/// A requirement id printed outside a code span (a heading, a SPEC id): the
/// characters Markdown would act on at a word edge are escaped. `_` next to a
/// non-alphanumeric or at either end is emphasis; `www.` starts an autolink.
pub fn md_id(id: &str) -> String {
    let cs: Vec<char> = id.chars().collect();
    let mut out = String::with_capacity(id.len() + 4);
    let mut www_dot = id.to_ascii_lowercase().starts_with("www.");
    for (k, c) in cs.iter().enumerate() {
        let edge = |o: Option<&char>| !o.is_some_and(|x| x.is_ascii_alphanumeric());
        let prev = if k == 0 { None } else { cs.get(k - 1) };
        match c {
            '_' | '*' if edge(prev) || edge(cs.get(k + 1)) => out.push_str(&format!("\\{c}")),
            '.' if www_dot => {
                www_dot = false;
                out.push_str("\\.");
            }
            _ => out.push(*c),
        }
    }
    out
}

/// [`md_span`] for a table cell: a `|` is escaped.
pub fn md_cell(s: &str) -> String {
    md_span(s).replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn both(s: &str) -> (String, bool) {
        key_names(s)
    }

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
        let (s, hit) = both("curl --token abc API_KEY=xyz auth=1 author=b test_value=1");
        assert_eq!(
            s,
            "curl --token [REDACTED] API_KEY=[REDACTED] auth=1 author=b test_value=1"
        );
        assert!(hit);
        let (s, _) = both("echo Authorization: Bearer abc");
        assert_eq!(s, "echo Authorization: [REDACTED]");
    }

    #[test]
    fn a_quoted_assignment_is_redacted_to_the_end() {
        let (s, hit) = both("grep -rn 'API_TOKEN=' src; test $? -eq 1");
        assert_eq!(s, "grep -rn 'API_TOKEN=[REDACTED]");
        assert!(hit);
        let (s, _) = both("sh -c 'API_TOKEN=abc make'");
        assert_eq!(s, "sh -c 'API_TOKEN=[REDACTED]");
    }

    #[test]
    fn uncertain_values_are_redacted_to_the_end() {
        let (s, _) = key_names("echo TOKEN=\"a b\" tail");
        assert_eq!(s, "echo TOKEN=[REDACTED]");
        let (s, _) = key_names("curl -H \"Authorization: Bearer x\" u");
        assert_eq!(s, "curl -H \"Authorization: [REDACTED]");
        let (s, _) = key_names("A=1;TOKEN=x;test run --env=API_KEY=y now");
        assert_eq!(
            s,
            "A=1;TOKEN=[REDACTED];test run --env=API_KEY=[REDACTED] now"
        );
    }

    #[test]
    fn paths_need_a_left_boundary() {
        assert!(left_ok(""));
        assert!(left_ok("cat "));
        assert!(left_ok("gcc -I"));
        assert!(left_ok("file://"));
        assert!(!left_ok("jest src"));
        assert!(!left_ok("curl https://host"));
    }

    #[test]
    fn md_id_neutralises_emphasis_and_autolinks() {
        assert_eq!(md_id("__R1__"), "\\_\\_R1\\_\\_");
        assert_eq!(md_id("www.evil.example"), "www\\.evil.example");
        assert_eq!(md_id("R2.sub-x_1"), "R2.sub-x_1");
    }

    #[test]
    fn md_span_fences_longer_than_inner_backticks() {
        // fde-deliver2 R4: padded only when CommonMark needs it.
        assert_eq!(md_span("a```b"), "````a```b````");
        assert_eq!(md_span("a\nb"), "`a b`");
    }

    #[test]
    fn csv_cell_guards_formulas_and_keeps_text() {
        assert_eq!(csv_cell("=1+1"), "\"'=1+1\"");
        assert_eq!(csv_cell("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_cell("-1"), "\"'-1\"");
    }
}
