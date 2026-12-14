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
        replace_user_dirs(&t)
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

/// Secret masking only (A6 formats 1 and 2), no path replacement; the flag
/// says that a secret value was replaced (fde-t22 export).
pub fn secrets_only(s: &str) -> (String, bool) {
    let (a, f1) = shapes(s);
    let (b, f2) = key_names(&a);
    (b, f1 || f2)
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
        // inside a `file` URL the slash that follows the authority stays
        let rep = if rep == "~" && url_authority_end(s.get(..i).unwrap_or("")) {
            "/~"
        } else {
            rep
        };
        out.push_str(if whole { rep } else { needle });
        last = end;
        pos = end;
    }
    out.push_str(s.get(last..).unwrap_or(""));
    out
}

/// Where the replaced region of a home path (`/Users/<name>`, `/home/<name>`,
/// `/var/home/<name>`) that follows `before` starts, or `None` when `before`
/// shows it is part of a longer path (`src/Users/x`, `https://host/home/x`,
/// `/opt/Users/x`). The text before it is peeled from the right, any number of
/// times and in any order: a run of extra slashes (`//Users/..`), the macOS
/// `/System/Volumes/Data` prefix, a `/Volumes/<volume>` (the volume is one run
/// of `[A-Za-z0-9._-]`, `Volumes` in any case; a volume name with a space is
/// not claimed), and then the authority of a `file` URL (`file://localhost`),
/// `vscode://file` or `vscode-insiders://file`, whose scheme is matched in any
/// case (specs fde-deliver2 R3, fde-deliver3 R4). The decision looks at the
/// text only, never at the file system.
fn user_dir_start(before: &str) -> Option<usize> {
    let mut rest = before;
    loop {
        if left_ok(rest) {
            return Some(rest.len());
        }
        if let Some(r) = strip_sep(rest) {
            rest = r;
            continue;
        }
        if let Some(r) = strip_dot_segment(rest) {
            // a `/.`, `/%2e` or `/..` segment in front of the prefix,
            // `/Volumes/..` included (fde-deliver4 R3 (a), (c))
            rest = r;
            continue;
        }
        let low = rest.to_ascii_lowercase();
        if let Some(h) = low.strip_suffix("/system/volumes/data") {
            rest = rest.get(..h.len())?;
            continue;
        }
        if let Some(p) = volume_start(&low) {
            rest = rest.get(..p)?;
            continue;
        }
        for auth in ["vscode-insiders://file", "vscode://file"] {
            if low.ends_with(auth) {
                let h = rest.get(..rest.len() - auth.len())?;
                return left_ok(h).then_some(rest.len());
            }
        }
        let p = low.rfind("file://")?;
        let auth = rest.get(p + 7..)?;
        return (auth.chars().all(url_host_char) && left_ok(rest.get(..p)?)).then_some(rest.len());
    }
}

/// `t` without one trailing separator (`/`, `%2F`, `%2f`, `%252F`, `%252f`).
fn strip_sep(t: &str) -> Option<&str> {
    t.strip_suffix('/')
        .or_else(|| t.strip_suffix("%252F"))
        .or_else(|| t.strip_suffix("%252f"))
        .or_else(|| t.strip_suffix("%2F"))
        .or_else(|| t.strip_suffix("%2f"))
}

/// `t` without one trailing dot unit: `.`, `%2e` or `%2E`.
fn strip_dot_unit(t: &str) -> Option<&str> {
    t.strip_suffix('.')
        .or_else(|| t.strip_suffix("%2e"))
        .or_else(|| t.strip_suffix("%2E"))
}

/// `t` without one trailing dot segment and the separator in front of it: a
/// `.` segment or a `..` segment (each dot unit written `.`, `%2e` or `%2E`).
fn strip_dot_segment(t: &str) -> Option<&str> {
    let one = strip_dot_unit(t)?;
    strip_dot_unit(one)
        .and_then(strip_sep)
        .or_else(|| strip_sep(one))
}

/// Byte length of the dot unit at the start of `t` (`.`, `%2e`, `%2E`); 0 when
/// there is none.
fn dot_len(t: &str) -> usize {
    if t.starts_with('.') {
        1
    } else if t.starts_with("%2e") || t.starts_with("%2E") {
        3
    } else {
        0
    }
}

fn url_host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '@' | '_')
}

/// The offset of the separator of a trailing `/volumes/<volume>` of the
/// lower-cased `low` (the separators may be `/`, `%2F`, `%252F` mixed). The
/// volume is any text with no separator, quote, backslash or line break, that
/// neither starts nor ends with a blank, of at most 255 characters (spec
/// fde-deliver4 R2 and A3: `/Volumes/Macintosh HD/Users/x` is one volume).
fn volume_start(low: &str) -> Option<usize> {
    low.rmatch_indices("volumes").find_map(|(q, _)| {
        let p = strip_sep(low.get(..q)?)?.len();
        let after = low.get(q + 7..)?;
        let n = sep_len(after);
        let vol = after.get(n..)?;
        let ok = n > 0
            && !vol.is_empty()
            && !vol.starts_with(is_blank)
            && !vol.ends_with(is_blank)
            && vol.chars().count() <= 255
            && !vol.contains(['/', '"', '\'', '\\', '\n', '\r'])
            && !vol.contains("%2f")
            && !vol.contains("%252f");
        ok.then_some(p)
    })
}

/// Whether `before` ends right where the path of a `file` URL starts: after
/// the authority of a `file` URL (`file://`, `file://localhost`),
/// `vscode://file` or `vscode-insiders://file`. A home path replaced there
/// becomes `/~`, so the slash after the authority stays (spec fde-deliver3 R5).
fn url_authority_end(before: &str) -> bool {
    let low = before.to_ascii_lowercase();
    if ["vscode://file", "vscode-insiders://file"]
        .iter()
        .any(|a| low.ends_with(a))
    {
        return true;
    }
    low.rfind("file://")
        .and_then(|p| low.get(p + 7..))
        .is_some_and(|auth| auth.chars().all(url_host_char))
}

/// Length of the path separator at the start of `t`: `/` (1), or `%2F` / `%2f`
/// (3); 0 when there is none.
fn sep_len(t: &str) -> usize {
    if t.starts_with('/') {
        1
    } else if t.starts_with("%252F") || t.starts_with("%252f") {
        5
    } else if t.starts_with("%2F") || t.starts_with("%2f") {
        3
    } else {
        0
    }
}

/// If a home path prefix starts at the separator at `i` of `s`, the end of its
/// name. The prefix is `Users` (any case), `home` or `var/home`, behind any
/// number of `/.` segments; the separators (`/`, `%2F`, `%2f`) may be mixed; a
/// run of separators and `./` segments stands between the prefix and the name,
/// which is a run of `[A-Za-z0-9._-]` minus a final `.` (so `%` ends it).
fn user_dir_at(s: &str, i: usize) -> Option<usize> {
    let mut p = i;
    loop {
        let n = sep_len(s.get(p..)?);
        if n == 0 {
            return None;
        }
        p += n;
        let t = s.get(p..).unwrap_or("");
        let d = dot_len(t);
        if d > 0 && sep_len(t.get(d..).unwrap_or("")) > 0 {
            p += d;
            continue;
        }
        break;
    }
    let t = s.get(p..)?;
    if t.get(..5).is_some_and(|w| w.eq_ignore_ascii_case("users")) {
        p += 5;
    } else if t.starts_with("home") {
        p += 4;
    } else if t.starts_with("var") {
        let q = p + 3;
        let n = sep_len(s.get(q..)?);
        if n == 0 || !s.get(q + n..)?.starts_with("home") {
            return None;
        }
        p = q + n + 4;
    } else {
        return None;
    }
    let mut seen = false;
    loop {
        let t = s.get(p..).unwrap_or("");
        let n = sep_len(t);
        if n > 0 {
            p += n;
            seen = true;
        } else if seen && dot_len(t) > 0 && sep_len(t.get(dot_len(t)..).unwrap_or("")) > 0 {
            p += dot_len(t);
        } else {
            break;
        }
    }
    if !seen {
        return None;
    }
    let name = s.get(p..)?;
    let run = name
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .count();
    let name_len = name.get(..run).unwrap_or("").trim_end_matches('.').len();
    (name_len > 0).then_some(p + name_len)
}

/// Every home path (see [`user_dir_at`]) bounded on the left
/// ([`user_dir_start`]) becomes `~`, or `/~` right after the authority of a
/// `file` URL ([`url_authority_end`]). The text after the name stays.
fn replace_user_dirs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut last, mut pos) = (0usize, 0usize);
    while pos < s.len() {
        if sep_len(s.get(pos..).unwrap_or("")) == 0 {
            pos += 1;
            continue;
        }
        let Some(end) = user_dir_at(s, pos) else {
            pos += 1;
            continue;
        };
        match user_dir_start(s.get(..pos).unwrap_or("")) {
            Some(st) if st >= last => {
                out.push_str(s.get(last..st).unwrap_or(""));
                let before = s.get(..st).unwrap_or("");
                out.push_str(if url_authority_end(before) { "/~" } else { "~" });
                last = end;
                pos = end;
            }
            _ => pos += 1,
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

/// A blank: an ASCII space or tab, or a character of the Unicode category Zs
/// (U+00A0, U+1680, U+2000-200A, U+202F, U+205F, U+3000). Line breaks are not
/// blanks.
fn is_blank(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// Byte length of the run of blanks at `p`.
fn blank_len(s: &str, p: usize) -> usize {
    s.get(p..).map_or(0, |t| {
        t.chars()
            .take_while(|c| is_blank(*c))
            .map(char::len_utf8)
            .sum()
    })
}

/// Byte length of the run of blanks and ASCII line breaks / white space at `p`.
fn space_len(s: &str, p: usize) -> usize {
    s.get(p..).map_or(0, |t| {
        t.chars()
            .take_while(|c| is_blank(*c) || c.is_ascii_whitespace())
            .map(char::len_utf8)
            .sum()
    })
}

/// Is a line break (LF or CR LF) at `p`, with something other than white space
/// after it? Then a scheme word before `p` is not the value itself: the scheme
/// word, the break and the value are one secret (spec fde-deliver4 R1 (b)).
fn line_break_then_value(s: &str, p: usize) -> bool {
    let t = s.get(p..).unwrap_or("");
    (t.starts_with('\n') || t.starts_with("\r\n"))
        && !s.get(p + space_len(s, p)..).unwrap_or("").is_empty()
}

/// A word that starts with `-` where the value of a white-space separated
/// `--name` is expected: is it the value? Not when it is `-` (stdin), `--` (end
/// of options), or when the flag itself ends in `-stdin`
/// (`--password-stdin -u alice`). Anything else (`-v`, `-sekret`, and since
/// fde-deliver4 R1 (a) also a long-option-looking word such as `--abc`) is a
/// value: a leak is worse than hiding one flag (spec fde-deliver4 A2).
fn dash_word_is_value(s: &str, vs: usize, flag: &str) -> bool {
    if flag.to_ascii_lowercase().ends_with("-stdin") {
        return false;
    }
    let word = s.get(vs..).unwrap_or("");
    let word = word
        .split(|c: char| c.is_ascii_whitespace())
        .next()
        .unwrap_or("");
    if word == "-" || word == "--" {
        return false;
    }
    true
}

/// A heredoc operator found at the value position of a secret key name.
struct Heredoc {
    delim: String,
    /// `<<-`: leading tabs are ignored when a line is compared to the delimiter.
    strip: bool,
    /// End of the delimiter word on the operator line.
    delim_end: usize,
    /// Offset of the `<<` of the operator.
    op: usize,
}

/// `<<` or `<<-` (not `<<<`) at `vs`, blanks, and a delimiter word (bare, `'`
/// or `"` quoted), with at least one line break somewhere after it.
fn heredoc_at(s: &str, vs: usize) -> Option<Heredoc> {
    let t = s.get(vs..)?;
    if !t.starts_with("<<") || t.starts_with("<<<") {
        return None;
    }
    let mut p = vs + 2;
    let strip = s.get(p..)?.starts_with('-');
    if strip {
        p += 1;
    }
    p += blank_len(s, p);
    let t = s.get(p..)?;
    let (delim, delim_end) = match t.chars().next()? {
        q @ ('\'' | '"') => {
            let inner = t.get(1..)?;
            let close = inner.find(q)?;
            (inner.get(..close)?, p + 1 + close + 1)
        }
        _ => {
            let n = t
                .find(|c: char| c.is_whitespace() || ";&|<>()'\"".contains(c))
                .unwrap_or(t.len());
            (t.get(..n)?, p + n)
        }
    };
    if delim.is_empty() || !s.get(delim_end..)?.contains('\n') {
        return None;
    }
    // CRLF (spec fde-deliver4 R4 (a)): the CR belongs to the delimiter word
    // only when the word ends directly at the CR of a CR LF line break.
    let mut delim = delim.to_owned();
    if s.get(delim_end..)?.starts_with("\r\n") {
        delim.push('\r');
    }
    Some(Heredoc {
        delim,
        strip,
        delim_end,
        op: vs,
    })
}

/// One heredoc operator of a command line.
struct Op {
    h: Heredoc,
    /// The operator stands at the value of a secret key name.
    secret: bool,
    /// The operator is certainly a heredoc: unquoted, outside `$((...))`
    /// (spec fde-deliver4 A14). A secret operator is always certain.
    certain: bool,
}

/// Every `<<` / `<<-` heredoc operator of the line `s[start..end]` in order
/// (`<<<` is a here-string, not an operator). The `secret` operators found at
/// a key name are marked; one that the scan did not see is added.
fn line_ops(s: &str, start: usize, end: usize, open: &[bool], secret: Vec<Heredoc>) -> Vec<Op> {
    let b = s.as_bytes();
    let mut ops: Vec<Op> = Vec::new();
    let mut j = start;
    while j < end {
        if b[j] != b'<' {
            j += 1;
            continue;
        }
        let run = run_len(b, j, |c| c == b'<');
        if run == 2 {
            if let Some(h) = heredoc_at(s, j) {
                let line = s.get(start..j).unwrap_or("");
                let in_arith = line.rfind("$((").is_some_and(|k| !line[k..].contains("))"));
                let certain = !open.get(j).copied().unwrap_or(true) && !in_arith;
                let secret = secret.iter().any(|x| x.op == j);
                j = h.delim_end.max(j + 2);
                ops.push(Op {
                    h,
                    secret,
                    certain: certain || secret,
                });
                continue;
            }
        }
        j += run;
    }
    for h in secret {
        if !ops.iter().any(|o| o.h.op == h.op) {
            ops.push(Op {
                h,
                secret: true,
                certain: true,
            });
        }
    }
    ops.sort_by_key(|o| o.h.op);
    ops
}

/// Read the body of `h` that starts at the line start `pos`: the range of the
/// body lines (`pos..` the start of the terminator line, or the end of the text
/// when it never closes) and where the next heredoc body starts. A terminator
/// line equals the delimiter exactly; the last line of the text, which has no
/// line break and so no room for a CR, also matches a delimiter without its CR.
fn read_body(s: &str, pos: usize, h: &Heredoc) -> ((usize, usize), usize) {
    let mut ls = pos;
    loop {
        if ls >= s.len() {
            return ((pos.min(s.len()), s.len()), s.len());
        }
        let le = s
            .get(ls..)
            .and_then(|t| t.find('\n'))
            .map_or(s.len(), |k| ls + k);
        let line = s.get(ls..le).unwrap_or("");
        let line = if h.strip {
            line.trim_start_matches('\t')
        } else {
            line
        };
        let last_line = le >= s.len();
        let bare = h.delim.strip_suffix('\r');
        if line == h.delim || (last_line && bare.is_some_and(|d| line == d)) {
            return ((pos, ls), if last_line { s.len() } else { le + 1 });
        }
        if last_line {
            return ((pos, s.len()), s.len());
        }
        ls = le + 1;
    }
}

/// The more operators whose reading is uncertain, the more readings; past this
/// many the body is hidden to the end of the text instead (restrictive side).
const MAX_UNCERTAIN_OPS: usize = 8;

/// The line runs `(start, end)` (byte ranges of whole lines, `end` just after
/// the line break of the last line) that some reading places in a secret body:
/// the readings are bash order and secret-first order, for every subset of the
/// uncertain operators. Overlapping or touching runs are merged.
fn secret_runs(s: &str, nl: usize, ops: &[Op]) -> Vec<(usize, usize)> {
    let uncertain: Vec<usize> = (0..ops.len()).filter(|k| !ops[*k].certain).collect();
    let first = nl + 1;
    if uncertain.len() > MAX_UNCERTAIN_OPS {
        return if first < s.len() {
            vec![(first, s.len())]
        } else {
            Vec::new()
        };
    }
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for mask in 0..(1usize << uncertain.len()) {
        let chosen: Vec<&Op> = (0..ops.len())
            .filter(|k| {
                ops[*k].certain
                    || uncertain
                        .iter()
                        .position(|u| u == k)
                        .is_some_and(|p| mask >> p & 1 == 1)
            })
            .map(|k| &ops[k])
            .collect();
        let mut secret_first: Vec<&Op> = chosen.iter().copied().filter(|o| o.secret).collect();
        secret_first.extend(chosen.iter().copied().filter(|o| !o.secret));
        for order in [chosen, secret_first] {
            let mut pos = first;
            for o in order {
                let ((a, e), next) = read_body(s, pos, &o.h);
                if o.secret && a < e {
                    runs.push((a, e));
                }
                pos = next;
            }
        }
    }
    runs.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, e) in runs {
        match merged.last_mut() {
            Some(m) if a <= m.1 => m.1 = m.1.max(e),
            _ => merged.push((a, e)),
        }
    }
    merged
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
/// or `：`, or an assignment operator (`:=`, `::=`, `?=`, `+=`), with any number
/// of blanks before it (an ASCII blank or a Unicode space separator such as
/// U+3000, [`is_blank`]) and any number of blanks and line breaks after it
/// (`SECRET_KEY = v`, `TOKEN=` + LF + `v`); for `--name`, white space or a
/// blank alone is a separator too, and a here-string `<<<` stands in for one
/// (`--token <<< v`, `--token=<<< v`). A word that starts with `-` after a
/// white-space separated `--name` is a value, except `-`, `--`, and any word
/// after a flag ending in `-stdin` ([`dash_word_is_value`]); a
/// long-option-looking word such as `--abc` is a value (fde-deliver4). When
/// its name part (up to the first `=`) is itself a secret name, the scan also
/// continues from it, at every word it reaches (`--a-token --b-token v` hides
/// both `--b-token` and `v`); a word with `=` is `name=value`. A
/// closing quote or `]` may stand between the name and the separator. After the
/// separator, a `<<<` and an authentication scheme word (`Bearer`, `Basic`,
/// `Token`, `Digest`, `OAuth`, `Negotiate`, any case, followed by blanks or by a
/// line break and a value) are skipped, after any key name (`API_TOKEN: Bearer v`), and are replaced
/// together with the value. A heredoc (`<<EOF`, `<<-EOF`, quoted delimiter) at
/// the value position keeps its operator line (the text after the delimiter is
/// scanned again) and the terminator line; the body becomes one `[REDACTED]`
/// line ([`heredoc_at`]). Every heredoc operator of the line is tracked in
/// order and the secret body is hidden under every reading ([`secret_runs`]);
/// a CR belongs to the delimiter only when the word ends at the CR of a CR LF. Otherwise the value alone is replaced only when its
/// end is certain: no quote is open where it starts, and it is a plain run up
/// to ASCII white space, `;`, `&` or the end without a quote, backslash, `$`,
/// backtick or parenthesis. Otherwise (and always for `Authorization`, whose
/// value has a scheme word) everything from the start of the value to the end
/// of the command becomes one `[REDACTED]`. The name, the separator and the
/// blanks stay; a surviving tail is the failure, so over-redaction is
/// accepted.
fn key_names(s: &str) -> (String, bool) {
    let b = s.as_bytes();
    let open = quote_open(s);
    let mut out = String::with_capacity(s.len());
    let (mut last, mut i, mut hit) = (0usize, 0usize, false);
    let mut pending: Vec<Heredoc> = Vec::new();
    let mut hd_end = 0usize;
    while i < b.len() {
        if b[i] == b'\n' && !pending.is_empty() {
            // the bodies of the heredocs of the line that ends here: every
            // operator of the line is tracked, the secret bodies are hidden
            // under every reading (spec fde-deliver4 R4 (b), (c))
            let line_start = s.get(..i).and_then(|t| t.rfind('\n')).map_or(0, |k| k + 1);
            let ops = line_ops(s, line_start, i, &open, std::mem::take(&mut pending));
            let mut emitted = false;
            for (a, end) in secret_runs(s, i, &ops) {
                out.push_str(s.get(last..a - 1).unwrap_or(""));
                out.push('\n');
                out.push_str(REDACTED);
                hit = true;
                let e = if end >= s.len() { s.len() } else { end - 1 };
                if e < s.len() && e > a && b[e - 1] == b'\r' {
                    out.push('\r');
                }
                last = e;
                emitted = true;
            }
            i = if emitted { last } else { i + 1 };
            continue;
        }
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
        // The separator after the name: `=` / `:` / full-width `＝` `：` or an
        // assignment operator (`:=`, `::=`, `?=`, `+=`), with blanks before
        // it; a here-string `<<<` also stands in for one.
        let p = k + blank_len(s, k);
        let tail = s.get(p..).unwrap_or("");
        let sep_len = if tail.starts_with("::=") {
            Some(3)
        } else if tail.starts_with(":=") || tail.starts_with("?=") || tail.starts_with("+=") {
            Some(2)
        } else if matches!(b.get(p), Some(b'=' | b':')) {
            Some(1)
        } else if tail.starts_with('＝') || tail.starts_with('：') {
            Some(3)
        } else if tail.starts_with("<<<") {
            Some(0)
        } else {
            None
        };
        let (vs, flag_form) = match sep_len {
            Some(n) => (p + n + space_len(s, p + n), false),
            None if name.starts_with("--")
                && s.get(k..)
                    .and_then(|t| t.chars().next())
                    .is_some_and(|c| c.is_ascii_whitespace() || is_blank(c)) =>
            {
                (k + space_len(s, k), true)
            }
            None => {
                i = e;
                continue;
            }
        };
        if flag_form && b.get(vs) == Some(&b'-') && !dash_word_is_value(s, vs, name) {
            // `--name -x`: a flag is not the value; resume the scan at it
            i = vs;
            continue;
        }
        // A heredoc after the name: its body is the secret (spec fde-deliver3
        // R3). The body is consumed at the next line break. A second heredoc
        // in the same command segment (no `|`, `;` or `&` since the previous
        // operator) is replaced like a plain value, and its body goes too.
        if let Some(h) = heredoc_at(s, vs) {
            let joined =
                !pending.is_empty() && !s.get(hd_end..vs).unwrap_or("").contains(['|', ';', '&']);
            hd_end = h.delim_end;
            let delim_end = h.delim_end;
            pending.push(h);
            if !joined {
                i = delim_end;
                continue;
            }
        }
        // A here-string operator and an authentication scheme word before the
        // value are replaced together with it.
        let mut v = vs;
        if s.get(v..).is_some_and(|t| t.starts_with("<<<")) {
            v += 3;
            v += space_len(s, v);
        }
        let wl = run_len(b, v, |c| c.is_ascii_alphabetic());
        let word = s.get(v..v + wl).unwrap_or("");
        if ["bearer", "basic", "token", "digest", "oauth", "negotiate"]
            .iter()
            .any(|w| word.eq_ignore_ascii_case(w))
            && (blank_len(s, v + wl) > 0 || line_break_then_value(s, v + wl))
        {
            v += wl;
            v += space_len(s, v);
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
            // A long-option-looking value whose name part (up to the first
            // `=`) is itself a secret name is also a flag: the scan continues
            // from it, so its own value is hidden too (spec fde-deliver4 A15).
            // A word with `=` is `name=value`; a `-stdin` flag takes no value.
            if flag_form
                && value.starts_with("--")
                && (if value.contains('=') {
                    // `--token --api-key= word`: the value is a bare
                    // `--name=` whose own value is the next word (backlog
                    // bfe97266 N1). Anything after the `=` is already
                    // inside this value, so only a trailing `=` resumes.
                    value
                        .strip_suffix('=')
                        .is_some_and(|n| !n.contains('=') && secret_name(n))
                } else {
                    secret_name(value)
                })
                && !value.to_ascii_lowercase().ends_with("-stdin")
            {
                i = value_at;
            }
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
