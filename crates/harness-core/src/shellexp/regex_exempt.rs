//! Regex-`$` exemption for [`super::scan_command`] (user ruling 2026-12-04).
//!
//! Ruling A: every `$` in a Bash command is Forbidden EXCEPT a `$` that is part
//! of a regular-expression pattern handed to a regex consumer. This module
//! decides that by PARSING, never by scanning raw text for look-alikes:
//!
//! 1. The command is split into shell words with quote tracking (reusing the
//!    [`super::Lexed`] contexts, so heredoc bodies and comments are never
//!    words). Each word keeps its cooked text plus a cooked-byte -> raw-byte
//!    map, so a regex byte found in the cooked text can be traced back to the
//!    exact raw `$` it came from.
//! 2. Words are grouped into simple commands. Only a recognised consumer in
//!    command position is parsed: `grep`/`egrep`/`rg`/`git grep` (pattern
//!    arguments), `sed` (address `/re/` and `s/re/` pattern part), `awk`
//!    (`/re/` literal), `perl` (`m//`, `s///`, `qr//`, bare `//`), `jq`
//!    (first string argument of `test`/`match`/`capture`/`sub`/`gsub`/`scan`/
//!    `splits`, and of `split` only in its two-argument form `split(re; flags)`)
//!    and `[[ x =~ re ]]` (right-hand side). A path-qualified consumer counts
//!    only from `/usr/bin`, `/bin`, `/usr/local/bin` or `/opt/homebrew/bin`.
//! 3. A per-consumer argument parser finds the regex spans. Anything the
//!    parser does not fully understand (unknown option, unterminated
//!    construct, `-F` fixed-string mode, ...) yields NO exemption: cannot
//!    determine -> the `$` stays Forbidden (fail closed).
//! 4. Even inside a regex span a `$` is exempt only when it can neither start
//!    a shell expansion nor an interpolation: it is not backslash-escaped by
//!    the shell, is not followed by a raw quote in unquoted context (`$'..'`
//!    is ANSI-C quoting there), and in the regex it is the last byte or is
//!    followed by `)`, `|`, `\` or whitespace. In addition, unless the `$` is
//!    inside single quotes, the RAW byte after it must be literal for the
//!    shell: end of text, whitespace, the closing `"` of a double-quoted span,
//!    or one of `/ | , : ) } ] > % ; & <`, or a backslash NOT followed by a
//!    newline (backslash-newline is a line continuation the shell deletes, so
//!    the `$` would join the next line's byte: `$(`, `$#`, `$!`, `$'`). `~` is
//!    not literal: zsh, which runs the Bash tool, expands `$~NAME`. A custom sed/perl delimiter there
//!    (`s(x$(id)(y(`, `s#x$#y#`, `m!x$!`, `sax$aya`) would be expanded by the
//!    shell, so it stays Forbidden.

use super::{Ctx, Lexed};

/// One shell word: cooked bytes (quotes and escapes removed) and, for every
/// cooked byte, the raw byte index it came from.
struct Word {
    cooked: Vec<u8>,
    map: Vec<usize>,
}

impl Word {
    fn text(&self) -> &[u8] {
        &self.cooked
    }
}

/// A regex span: (word index, cooked start, cooked end exclusive).
type Span = (usize, usize, usize);

/// For every raw byte index: is it a regex `$` (see module docs, rule 4)?
pub(super) fn regex_dollar_positions(command: &str, lexed: &Lexed) -> Vec<bool> {
    let b = command.as_bytes();
    let mut exempt = vec![false; b.len()];
    for seg in segments(b, lexed) {
        for (wi, s, e) in segment_spans(&seg) {
            let Some(w) = seg.get(wi) else { continue };
            mark(&mut exempt, b, lexed, w, s, e);
        }
    }
    exempt
}

/// Is the raw byte after the `$` at `raw` one the shell leaves literal? End of
/// text, whitespace, the closing `"` of a double-quoted span, or a punctuation
/// byte that cannot start a `$` expansion.
fn shell_literal_after_dollar(b: &[u8], raw: usize, ctx: Ctx) -> bool {
    match b.get(raw + 1) {
        None => true,
        Some(b' ' | b'\t' | b'\n') => true,
        Some(b'"') => ctx == Ctx::Double,
        // Backslash-newline is deleted by the shell: the `$` then joins the
        // next line's byte, so refuse the exemption (fail closed).
        Some(b'\\') => b.get(raw + 2) != Some(&b'\n'),
        // `~` is deliberately absent: zsh expands `$~NAME`.
        Some(c) => b"/|,:)}]>%;&<".contains(c),
    }
}

fn mark(exempt: &mut [bool], b: &[u8], lexed: &Lexed, w: &Word, s: usize, e: usize) {
    for k in s..e.min(w.cooked.len()) {
        if w.cooked[k] != b'$' {
            continue;
        }
        let Some(&raw) = w.map.get(k) else { continue };
        if b.get(raw) != Some(&b'$') || lexed.escaped.get(raw).copied().unwrap_or(true) {
            continue;
        }
        let ctx = lexed.ctx.get(raw).copied().unwrap_or(Ctx::Normal);
        if matches!(
            ctx,
            Ctx::Comment | Ctx::HeredocQuoted | Ctx::HeredocUnquoted
        ) {
            continue;
        }
        // `$'..'` / `$".."` in unquoted context is ANSI-C / locale quoting.
        if ctx == Ctx::Normal && matches!(b.get(raw + 1), Some(b'\'' | b'"')) {
            continue;
        }
        // The shell sees the RAW next byte: a custom sed/perl delimiter such as
        // `(`, `#`, `!` or a letter right after `$` would be expanded by it
        // (`$(`, `$#`, `$!`, `$aya`). Single quotes make any `$` literal.
        if ctx != Ctx::Single && !shell_literal_after_dollar(b, raw, ctx) {
            continue;
        }
        let next_ok = k + 1 >= e
            || matches!(
                w.cooked.get(k + 1),
                Some(b')' | b'|' | b'\\' | b' ' | b'\t' | b'\n')
            );
        if next_ok {
            if let Some(slot) = exempt.get_mut(raw) {
                *slot = true;
            }
        }
    }
}

// ---------------------------------------------------------------- tokenizer

#[derive(Default)]
struct Tok {
    out: Vec<Vec<Word>>,
    cur: Vec<Word>,
    word: Option<Word>,
    /// The next word is a redirection target and is dropped.
    drop_next: bool,
    /// Inside `[[ ... ]]`: only whitespace separates words.
    dbracket: bool,
}

impl Tok {
    fn word_mut(&mut self) -> &mut Word {
        self.word.get_or_insert_with(|| Word {
            cooked: Vec::new(),
            map: Vec::new(),
        })
    }

    fn end_word(&mut self) {
        let Some(w) = self.word.take() else { return };
        if self.drop_next {
            self.drop_next = false;
            return;
        }
        let is_open = self.cur.is_empty() && w.text() == b"[[";
        let is_close = self.dbracket && w.text() == b"]]";
        self.cur.push(w);
        if is_open {
            self.dbracket = true;
        }
        if is_close {
            self.dbracket = false;
            let done = std::mem::take(&mut self.cur);
            self.out.push(done);
        }
    }

    fn end_seg(&mut self) {
        self.end_word();
        if !self.cur.is_empty() {
            let done = std::mem::take(&mut self.cur);
            self.out.push(done);
        }
        self.drop_next = false;
    }
}

/// Split the command into simple-command word lists. Redirection targets are
/// dropped; heredoc bodies and comments never appear.
fn segments(b: &[u8], lexed: &Lexed) -> Vec<Vec<Word>> {
    let n = b.len();
    let mut t = Tok::default();
    let mut i = 0;
    while i < n {
        let c = b[i];
        if matches!(
            lexed.ctx[i],
            Ctx::Comment | Ctx::HeredocQuoted | Ctx::HeredocUnquoted
        ) {
            t.end_word();
            i += 1;
            continue;
        }
        match c {
            b'\\' => {
                let w = t.word_mut();
                match b.get(i + 1) {
                    Some(b'\n') => i += 2,
                    Some(&x) => {
                        w.cooked.push(x);
                        w.map.push(i + 1);
                        i += 2;
                    }
                    None => i += 1,
                }
            }
            b'\'' => {
                let w = t.word_mut();
                let mut j = i + 1;
                while j < n && b[j] != b'\'' {
                    w.cooked.push(b[j]);
                    w.map.push(j);
                    j += 1;
                }
                i = j + 1;
            }
            b'"' => {
                let w = t.word_mut();
                let mut j = i + 1;
                while j < n && b[j] != b'"' {
                    if b[j] == b'\\' && j + 1 < n {
                        if b"$`\"\\".contains(&b[j + 1]) {
                            w.cooked.push(b[j + 1]);
                            w.map.push(j + 1);
                        } else if b[j + 1] != b'\n' {
                            w.cooked.push(b'\\');
                            w.map.push(j);
                            w.cooked.push(b[j + 1]);
                            w.map.push(j + 1);
                        }
                        j += 2;
                        continue;
                    }
                    w.cooked.push(b[j]);
                    w.map.push(j);
                    j += 1;
                }
                i = j + 1;
            }
            b' ' | b'\t' => {
                t.end_word();
                i += 1;
            }
            b'\n' => {
                t.end_seg();
                t.dbracket = false;
                i += 1;
            }
            b';' | b'&' | b'|' | b'(' | b')' if !t.dbracket => {
                // `>&2` / `<&3`: the `&` belongs to the redirection.
                if c == b'&' && i > 0 && matches!(b[i - 1], b'<' | b'>') {
                    i += 1;
                    continue;
                }
                t.end_seg();
                i += 1;
            }
            b'<' | b'>' if !t.dbracket => {
                // `2>file`: the fd digits are not an argument.
                if t.word.as_ref().is_some_and(|w| {
                    !w.cooked.is_empty() && w.cooked.iter().all(u8::is_ascii_digit)
                }) {
                    t.word = None;
                }
                t.end_word();
                t.drop_next = true;
                i += 1;
            }
            _ => {
                let w = t.word_mut();
                w.cooked.push(c);
                w.map.push(i);
                i += 1;
            }
        }
    }
    t.end_seg();
    t.out
}

// ------------------------------------------------------------ segment level

/// Directories whose binaries are trusted as the consumers they are named.
const SYSTEM_BINS: [&[u8]; 4] = [
    b"/usr/bin",
    b"/bin",
    b"/usr/local/bin",
    b"/opt/homebrew/bin",
];

const SKIP_WORDS: [&[u8]; 9] = [
    b"{", b"!", b"then", b"do", b"else", b"elif", b"if", b"while", b"until",
];

fn is_assignment(w: &[u8]) -> bool {
    let Some(eq) = w.iter().position(|&c| c == b'=') else {
        return false;
    };
    eq > 0
        && !w[0].is_ascii_digit()
        && w[..eq]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_')
}

fn segment_spans(seg: &[Word]) -> Vec<Span> {
    let mut k = 0;
    while k < seg.len() && (SKIP_WORDS.contains(&seg[k].text()) || is_assignment(seg[k].text())) {
        k += 1;
    }
    let Some(cmd) = seg.get(k) else {
        return Vec::new();
    };
    let args = k + 1;
    // An absolute path is judged by its basename (`/usr/bin/grep`); a relative
    // or bare-slash path (`./grep`) is not a known consumer.
    let name: &[u8] = match cmd.text().iter().rposition(|&c| c == b'/') {
        Some(p) if SYSTEM_BINS.contains(&&cmd.text()[..p]) => &cmd.text()[p + 1..],
        // `/tmp/grep` is not a trusted consumer: keep the full path so no
        // consumer arm matches.
        _ => cmd.text(),
    };
    let r = match name {
        b"[[" => dbracket(seg, args),
        b"grep" | b"egrep" => grep_like(seg, args, &GREP),
        b"rg" => grep_like(seg, args, &RG),
        b"git" => git_grep(seg, args),
        b"sed" => sed(seg, args),
        b"awk" | b"gawk" | b"mawk" => awk(seg, args),
        b"perl" => perl(seg, args),
        b"jq" => jq(seg, args),
        _ => None,
    };
    r.unwrap_or_default()
}

/// `git [global options] grep ...`: skip the global options, then parse the
/// `grep` subcommand. An unknown global option or another subcommand: no
/// exemption (fail closed).
fn git_grep(seg: &[Word], mut i: usize) -> Option<Vec<Span>> {
    while let Some(w) = seg.get(i) {
        match w.text() {
            b"grep" => return grep_like(seg, i + 1, &GITGREP),
            b"-C" | b"-c" | b"--git-dir" | b"--work-tree" | b"--namespace" | b"--exec-path"
            | b"--super-prefix" | b"--config-env" => i += 2,
            b"--no-pager"
            | b"--paginate"
            | b"-p"
            | b"-P"
            | b"--bare"
            | b"--no-replace-objects"
            | b"--literal-pathspecs"
            | b"--glob-pathspecs"
            | b"--noglob-pathspecs"
            | b"--icase-pathspecs"
            | b"--no-optional-locks" => i += 1,
            t if t.starts_with(b"--") && t.contains(&b'=') => i += 1,
            _ => return None,
        }
    }
    None
}

fn dbracket(seg: &[Word], args: usize) -> Option<Vec<Span>> {
    let mut out = Vec::new();
    for (i, w) in seg.iter().enumerate().skip(args) {
        if w.text() == b"=~" {
            let rhs = seg.get(i + 1)?;
            out.push((i + 1, 0, rhs.cooked.len()));
        }
    }
    Some(out)
}

// ------------------------------------------------------------ option parser

struct Spec {
    short_noarg: &'static str,
    short_arg: &'static str,
    long_noarg: &'static [&'static str],
    /// (name, number of separate-word values)
    long_arg: &'static [(&'static str, usize)],
}

/// (option name, value location: word index + cooked offset)
type Opt = (String, Vec<(usize, usize)>);

struct Parsed {
    opts: Vec<Opt>,
    pos: Vec<usize>,
}

impl Parsed {
    fn has(&self, name: &str) -> bool {
        self.opts.iter().any(|(n, _)| n == name)
    }
    fn vals<'a>(&'a self, name: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
        self.opts
            .iter()
            .filter(move |(n, _)| n == name)
            .flat_map(|(_, v)| v.iter().copied())
    }
}

fn parse_opts(seg: &[Word], from: usize, spec: &Spec) -> Option<Parsed> {
    let mut p = Parsed {
        opts: Vec::new(),
        pos: Vec::new(),
    };
    let mut i = from;
    while i < seg.len() {
        let t = seg[i].text();
        if t == b"--" {
            p.pos.extend(i + 1..seg.len());
            return Some(p);
        }
        if t.len() < 2 || t[0] != b'-' {
            p.pos.push(i);
            i += 1;
            continue;
        }
        if t[1] == b'-' {
            let body = &t[2..];
            let (name, attached) = match body.iter().position(|&c| c == b'=') {
                Some(e) => (&body[..e], Some(e + 3)),
                None => (body, None),
            };
            let name = String::from_utf8_lossy(name).into_owned();
            if let Some(&(_, cnt)) = spec.long_arg.iter().find(|(n, _)| *n == name) {
                let mut vals = Vec::new();
                if let Some(off) = attached {
                    vals.push((i, off));
                } else {
                    for k in 0..cnt {
                        seg.get(i + 1 + k)?;
                        vals.push((i + 1 + k, 0));
                    }
                    i += cnt;
                }
                p.opts.push((name, vals));
            } else if spec.long_noarg.contains(&name.as_str()) {
                p.opts.push((name, Vec::new()));
            } else {
                return None;
            }
            i += 1;
            continue;
        }
        // short cluster
        let mut k = 1;
        while k < t.len() {
            let ch = t[k] as char;
            if spec.short_arg.contains(ch) {
                if k + 1 < t.len() {
                    p.opts.push((ch.to_string(), vec![(i, k + 1)]));
                } else {
                    seg.get(i + 1)?;
                    p.opts.push((ch.to_string(), vec![(i + 1, 0)]));
                    i += 1;
                }
                break;
            } else if spec.short_noarg.contains(ch) {
                p.opts.push((ch.to_string(), Vec::new()));
                k += 1;
            } else {
                return None;
            }
        }
        i += 1;
    }
    Some(p)
}

fn span_of(seg: &[Word], (wi, off): (usize, usize)) -> Option<Span> {
    let w = seg.get(wi)?;
    Some((wi, off, w.cooked.len()))
}

// ------------------------------------------------------------ grep family

const GREP: Spec = Spec {
    short_noarg: "aEFGHIJLPRTUVZbchilnoqrsuvwxyz0123456789",
    short_arg: "efABCmdD",
    long_noarg: &[
        "extended-regexp",
        "fixed-strings",
        "basic-regexp",
        "perl-regexp",
        "ignore-case",
        "no-ignore-case",
        "word-regexp",
        "line-regexp",
        "invert-match",
        "count",
        "color",
        "colour",
        "files-with-matches",
        "files-without-match",
        "line-number",
        "no-filename",
        "with-filename",
        "only-matching",
        "quiet",
        "silent",
        "no-messages",
        "recursive",
        "dereference-recursive",
        "null",
        "null-data",
        "text",
        "initial-tab",
        "byte-offset",
        "binary",
        "unix-byte-offsets",
        "line-buffered",
    ],
    long_arg: &[
        ("regexp", 1),
        ("file", 1),
        ("after-context", 1),
        ("before-context", 1),
        ("context", 1),
        ("max-count", 1),
        ("include", 1),
        ("exclude", 1),
        ("exclude-dir", 1),
        ("exclude-from", 1),
        ("directories", 1),
        ("devices", 1),
        ("binary-files", 1),
        ("label", 1),
        ("group-separator", 1),
    ],
};

const RG: Spec = Spec {
    short_noarg: "abcFhHiIlLnNopPqsSuUvVwxz0.",
    short_arg: "efgmtTABCjMEdr",
    long_noarg: &[
        "hidden",
        "ignore-case",
        "smart-case",
        "case-sensitive",
        "count",
        "files-with-matches",
        "files-without-match",
        "line-number",
        "no-line-number",
        "no-heading",
        "heading",
        "column",
        "fixed-strings",
        "word-regexp",
        "line-regexp",
        "invert-match",
        "only-matching",
        "quiet",
        "no-messages",
        "follow",
        "multiline",
        "pcre2",
        "json",
        "stats",
        "vimgrep",
        "with-filename",
        "no-filename",
        "text",
        "null",
        "no-ignore",
        "no-config",
        "unrestricted",
        "trim",
        "sort-files",
        "pretty",
        "passthru",
        "crlf",
        "multiline-dotall",
        "no-pcre2",
    ],
    long_arg: &[
        ("regexp", 1),
        ("file", 1),
        ("glob", 1),
        ("iglob", 1),
        ("type", 1),
        ("type-not", 1),
        ("max-count", 1),
        ("max-depth", 1),
        ("max-columns", 1),
        ("threads", 1),
        ("after-context", 1),
        ("before-context", 1),
        ("context", 1),
        ("replace", 1),
        ("color", 1),
        ("sort", 1),
        ("sortr", 1),
        ("ignore-file", 1),
        ("type-add", 1),
        ("encoding", 1),
        ("colors", 1),
        ("context-separator", 1),
        ("path-separator", 1),
        ("engine", 1),
        ("max-filesize", 1),
    ],
};

const GITGREP: Spec = Spec {
    short_noarg: "aEFGPIHhiLlnoqvwWcpzr",
    short_arg: "efABCm",
    long_noarg: &[
        "cached",
        "no-index",
        "untracked",
        "no-exclude-standard",
        "exclude-standard",
        "recurse-submodules",
        "text",
        "ignore-case",
        "word-regexp",
        "invert-match",
        "full-name",
        "extended-regexp",
        "basic-regexp",
        "perl-regexp",
        "fixed-strings",
        "line-number",
        "column",
        "files-with-matches",
        "name-only",
        "files-without-match",
        "count",
        "only-matching",
        "quiet",
        "and",
        "or",
        "not",
        "all-match",
        "heading",
        "break",
        "function-context",
        "show-function",
        "null",
        "no-color",
        "color",
        "textconv",
        "no-textconv",
        "recursive",
        "no-recursive",
        "no-line-number",
    ],
    long_arg: &[
        ("max-depth", 1),
        ("threads", 1),
        ("after-context", 1),
        ("before-context", 1),
        ("context", 1),
        ("max-count", 1),
        ("file", 1),
        ("regexp", 1),
    ],
};

fn grep_like(seg: &[Word], from: usize, spec: &Spec) -> Option<Vec<Span>> {
    let p = parse_opts(seg, from, spec)?;
    // `$` under fixed-string mode is a literal, not a regex: no exemption.
    if p.has("F") || p.has("fixed-strings") {
        return Some(Vec::new());
    }
    let mut spans = Vec::new();
    let mut have_patterns = false;
    for name in ["e", "regexp"] {
        for loc in p.vals(name) {
            spans.push(span_of(seg, loc)?);
            have_patterns = true;
        }
    }
    if !have_patterns && !p.has("f") && !p.has("file") {
        let first = *p.pos.first()?;
        spans.push(span_of(seg, (first, 0))?);
    }
    Some(spans)
}

// ------------------------------------------------------------------ sed

const SED: Spec = Spec {
    short_noarg: "nEersuzb",
    short_arg: "efl",
    long_noarg: &[
        "quiet",
        "silent",
        "regexp-extended",
        "in-place",
        "separate",
        "null-data",
        "posix",
        "debug",
        "sandbox",
        "follow-symlinks",
        "unbuffered",
        "binary",
        "zero-terminated",
    ],
    long_arg: &[("expression", 1), ("file", 1), ("line-length", 1)],
};

fn sed(seg: &[Word], from: usize) -> Option<Vec<Span>> {
    let p = parse_sed_opts(seg, from)?;
    let mut scripts: Vec<(usize, usize)> = Vec::new();
    for name in ["e", "expression"] {
        scripts.extend(p.vals(name));
    }
    let has_e = !scripts.is_empty();
    if !has_e && !p.has("f") && !p.has("file") {
        // BSD `sed -i SUFFIX script` vs GNU `sed -i script`: cannot tell which
        // positional is the script -> no exemption.
        if p.has("i") || p.has("in-place") {
            return None;
        }
        scripts.push((*p.pos.first()?, 0));
    }
    let mut spans = Vec::new();
    for (wi, off) in scripts {
        let w = seg.get(wi)?;
        let text = w.cooked.get(off..)?;
        for (s, e) in sed_regex_ranges(text)? {
            spans.push((wi, off + s, off + e));
        }
    }
    Some(spans)
}

/// sed accepts `-i[SUFFIX]` (attached) and `-s`, `-E`...: reuse the generic
/// parser with `i` treated as a no-argument flag (attached suffix is an
/// unknown letter and so yields None -> no exemption).
fn parse_sed_opts(seg: &[Word], from: usize) -> Option<Parsed> {
    const S: Spec = Spec {
        short_noarg: "nEersuzbi",
        short_arg: "efl",
        long_noarg: SED.long_noarg,
        long_arg: SED.long_arg,
    };
    parse_opts(seg, from, &S)
}

fn read_delimited(s: &[u8], i: &mut usize, delim: u8) -> Option<(usize, usize)> {
    let start = *i;
    while *i < s.len() {
        match s[*i] {
            b'\\' => *i += 2,
            c if c == delim => {
                let end = *i;
                *i += 1;
                return Some((start, end));
            }
            _ => *i += 1,
        }
    }
    None
}

fn skip_ws(s: &[u8], i: &mut usize) {
    while *i < s.len() && matches!(s[*i], b' ' | b'\t') {
        *i += 1;
    }
}

fn skip_to_eol(s: &[u8], i: &mut usize) {
    while *i < s.len() && s[*i] != b'\n' {
        *i += 1;
    }
}

fn sed_regex_ranges(s: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b';') {
            i += 1;
        }
        if i >= s.len() {
            return Some(out);
        }
        // addresses
        for round in 0..2 {
            match s[i] {
                b'/' | b'\\' => {
                    let delim = if s[i] == b'/' {
                        i += 1;
                        b'/'
                    } else {
                        let d = *s.get(i + 1)?;
                        i += 2;
                        d
                    };
                    out.push(read_delimited(s, &mut i, delim)?);
                    while i < s.len() && matches!(s[i], b'I' | b'M') {
                        i += 1;
                    }
                }
                b'$' => i += 1,
                b'0'..=b'9' => {
                    while i < s.len() && (s[i].is_ascii_digit() || s[i] == b'~') {
                        i += 1;
                    }
                }
                b'+' | b'~' if round == 1 => {
                    i += 1;
                    while i < s.len() && s[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                _ => break,
            }
            skip_ws(s, &mut i);
            if round == 0 && s.get(i) == Some(&b',') {
                i += 1;
                skip_ws(s, &mut i);
            } else {
                break;
            }
        }
        skip_ws(s, &mut i);
        while s.get(i) == Some(&b'!') {
            i += 1;
            skip_ws(s, &mut i);
        }
        let cmd = *s.get(i)?;
        i += 1;
        match cmd {
            b'{' | b'}' => {}
            b's' => {
                let delim = *s.get(i)?;
                i += 1;
                out.push(read_delimited(s, &mut i, delim)?);
                read_delimited(s, &mut i, delim)?;
                while i < s.len() && !matches!(s[i], b' ' | b'\t' | b'\n' | b';' | b'}') {
                    if s[i] == b'w' {
                        skip_to_eol(s, &mut i);
                    } else {
                        i += 1;
                    }
                }
            }
            b'y' => {
                let delim = *s.get(i)?;
                i += 1;
                read_delimited(s, &mut i, delim)?;
                read_delimited(s, &mut i, delim)?;
            }
            b'p' | b'd' | b'D' | b'n' | b'N' | b'g' | b'G' | b'h' | b'H' | b'x' | b'P' | b'z'
            | b'F' | b'=' => {}
            b'q' | b'Q' | b'l' | b'L' => {
                skip_ws(s, &mut i);
                while i < s.len() && s[i].is_ascii_digit() {
                    i += 1;
                }
            }
            b'a' | b'i' | b'c' | b'r' | b'R' | b'w' | b'W' | b'#' => skip_to_eol(s, &mut i),
            b'b' | b't' | b'T' | b':' => {
                while i < s.len() && !matches!(s[i], b'\n' | b';' | b'}') {
                    i += 1;
                }
            }
            _ => return None,
        }
    }
}

// ------------------------------------------------------------------ awk

fn awk(seg: &[Word], from: usize) -> Option<Vec<Span>> {
    const AWK: Spec = Spec {
        short_noarg: "bcnPrsSNMt",
        short_arg: "Fvfe",
        long_noarg: &["posix", "traditional", "re-interval", "sandbox"],
        long_arg: &[
            ("source", 1),
            ("file", 1),
            ("assign", 1),
            ("field-separator", 1),
        ],
    };
    let p = parse_opts(seg, from, &AWK)?;
    let mut progs: Vec<(usize, usize)> = p.vals("e").chain(p.vals("source")).collect();
    if progs.is_empty() && !p.has("f") && !p.has("file") {
        progs.push((*p.pos.first()?, 0));
    }
    let mut spans = Vec::new();
    for (wi, off) in progs {
        let text = seg.get(wi)?.cooked.get(off..)?;
        for (s, e) in awk_regex_ranges(text)? {
            spans.push((wi, off + s, off + e));
        }
    }
    Some(spans)
}

const AWK_OPERAND_EXPECTED: [&[u8]; 12] = [
    b"print", b"printf", b"return", b"in", b"if", b"while", b"else", b"do", b"exit", b"delete",
    b"getline", b"case",
];

fn awk_regex_ranges(s: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    let mut prev_operand = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        match c {
            b' ' | b'\t' | b'\r' => i += 1,
            b'\n' => {
                prev_operand = false;
                i += 1;
            }
            b'#' => skip_to_eol(s, &mut i),
            b'"' => {
                i += 1;
                loop {
                    match *s.get(i)? {
                        b'\\' => i += 2,
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
                prev_operand = true;
            }
            b'/' if !prev_operand => {
                let start = i + 1;
                let mut j = start;
                let mut in_br = false;
                loop {
                    match *s.get(j)? {
                        b'\\' => j += 2,
                        b'[' if !in_br => {
                            in_br = true;
                            j += 1;
                            if s.get(j) == Some(&b'^') {
                                j += 1;
                            }
                            if s.get(j) == Some(&b']') {
                                j += 1;
                            }
                        }
                        b']' if in_br => {
                            in_br = false;
                            j += 1;
                        }
                        b'/' if !in_br => break,
                        _ => j += 1,
                    }
                }
                out.push((start, j));
                i = j + 1;
                prev_operand = true;
            }
            b'/' => {
                prev_operand = false;
                i += 1;
            }
            b')' | b']' => {
                prev_operand = true;
                i += 1;
            }
            b'+' | b'-' if s.get(i + 1) == Some(&c) => i += 2,
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                let st = i;
                while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_') {
                    i += 1;
                }
                prev_operand = !AWK_OPERAND_EXPECTED.contains(&&s[st..i]);
            }
            _ => {
                prev_operand = false;
                i += 1;
            }
        }
    }
    Some(out)
}

// ----------------------------------------------------------------- perl

fn perl(seg: &[Word], from: usize) -> Option<Vec<Span>> {
    let mut spans = Vec::new();
    let mut i = from;
    while i < seg.len() {
        let t = seg[i].text();
        if t == b"--" || t.len() < 2 || t[0] != b'-' {
            break;
        }
        if t[1] == b'-' {
            return None;
        }
        let mut k = 1;
        while k < t.len() {
            match t[k] {
                b'n' | b'p' | b'a' | b's' | b'w' | b'W' | b't' | b'T' | b'u' | b'U' | b'c'
                | b'S' => {
                    k += 1;
                }
                b'e' | b'E' => {
                    let (wi, off) = if k + 1 < t.len() {
                        (i, k + 1)
                    } else {
                        seg.get(i + 1)?;
                        i += 1;
                        (i, 0)
                    };
                    let text = seg.get(wi)?.cooked.get(off..)?;
                    for (s, e) in perl_regex_ranges(text)? {
                        spans.push((wi, off + s, off + e));
                    }
                    break;
                }
                // attached-argument options: the rest of the cluster is the value
                b'i' | b'0' | b'l' | b'M' | b'm' | b'F' | b'I' | b'x' | b'C' => break,
                _ => return None,
            }
        }
        i += 1;
    }
    Some(spans)
}

fn closer(open: u8) -> Option<u8> {
    match open {
        b'{' => Some(b'}'),
        b'(' => Some(b')'),
        b'[' => Some(b']'),
        b'<' => Some(b'>'),
        _ => None,
    }
}

/// Read a perl quote-like body starting just after the opening delimiter.
fn perl_body(s: &[u8], i: &mut usize, open: u8) -> Option<(usize, usize)> {
    let close = closer(open);
    let start = *i;
    let mut depth = 0usize;
    while *i < s.len() {
        let c = s[*i];
        if c == b'\\' {
            *i += 2;
            continue;
        }
        match close {
            Some(cl) => {
                if c == open {
                    depth += 1;
                } else if c == cl {
                    if depth == 0 {
                        let end = *i;
                        *i += 1;
                        return Some((start, end));
                    }
                    depth -= 1;
                }
            }
            None => {
                if c == open {
                    let end = *i;
                    *i += 1;
                    return Some((start, end));
                }
            }
        }
        *i += 1;
    }
    None
}

fn perl_flags(s: &[u8], i: &mut usize) {
    while *i < s.len() && s[*i].is_ascii_alphabetic() {
        *i += 1;
    }
}

fn perl_regex_ranges(s: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    let mut prev_operand = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        match c {
            b' ' | b'\t' | b'\r' => i += 1,
            b'\n' => {
                prev_operand = false;
                i += 1;
            }
            b'#' => skip_to_eol(s, &mut i),
            b'"' | b'\'' | b'`' => {
                i += 1;
                perl_body(s, &mut i, c)?;
                prev_operand = true;
            }
            b'$' | b'@' | b'%' => {
                i += 1;
                if i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_') {
                    while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_') {
                        i += 1;
                    }
                } else if i < s.len() {
                    i += 1;
                }
                prev_operand = true;
            }
            b'/' if !prev_operand => {
                i += 1;
                out.push(perl_body(s, &mut i, b'/')?);
                perl_flags(s, &mut i);
                prev_operand = true;
            }
            b')' | b']' => {
                prev_operand = true;
                i += 1;
            }
            c if c.is_ascii_digit() => {
                while i < s.len() && s[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                prev_operand = true;
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let st = i;
                while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_') {
                    i += 1;
                }
                let id = &s[st..i];
                let delim = s.get(i).copied();
                let quote_like = matches!(
                    id,
                    b"m" | b"qr" | b"s" | b"tr" | b"y" | b"q" | b"qq" | b"qw"
                );
                match delim {
                    Some(d) if quote_like && b"/!|#{([<:~%".contains(&d) => {
                        i += 1;
                        let first = perl_body(s, &mut i, d)?;
                        match id {
                            b"m" | b"qr" => out.push(first),
                            b"s" => {
                                out.push(first);
                                let d2 = if closer(d).is_some() {
                                    skip_ws(s, &mut i);
                                    let o = *s.get(i)?;
                                    i += 1;
                                    o
                                } else {
                                    d
                                };
                                perl_body(s, &mut i, d2)?;
                            }
                            b"tr" | b"y" => {
                                let d2 = if closer(d).is_some() {
                                    skip_ws(s, &mut i);
                                    let o = *s.get(i)?;
                                    i += 1;
                                    o
                                } else {
                                    d
                                };
                                perl_body(s, &mut i, d2)?;
                            }
                            _ => {}
                        }
                        perl_flags(s, &mut i);
                        prev_operand = true;
                    }
                    _ => prev_operand = false,
                }
            }
            _ => {
                prev_operand = false;
                i += 1;
            }
        }
    }
    Some(out)
}

// ------------------------------------------------------------------- jq

fn jq(seg: &[Word], from: usize) -> Option<Vec<Span>> {
    const JQ: Spec = Spec {
        short_noarg: "cCeSnrRjasMh",
        short_arg: "fL",
        long_noarg: &[
            "seq",
            "stream",
            "tab",
            "raw-output",
            "compact-output",
            "null-input",
            "raw-input",
            "slurp",
            "sort-keys",
            "color-output",
            "monochrome-output",
            "ascii-output",
            "exit-status",
            "unbuffered",
            "join-output",
            "raw-output0",
            "stream-errors",
            "args",
            "jsonargs",
        ],
        long_arg: &[
            ("indent", 1),
            ("from-file", 1),
            ("library-path", 1),
            ("arg", 2),
            ("argjson", 2),
            ("slurpfile", 2),
            ("rawfile", 2),
        ],
    };
    let p = parse_opts(seg, from, &JQ)?;
    if p.has("f") || p.has("from-file") {
        return Some(Vec::new());
    }
    let wi = *p.pos.first()?;
    let text = &seg.get(wi)?.cooked;
    let mut spans = Vec::new();
    for (s, e) in jq_regex_ranges(text)? {
        spans.push((wi, s, e));
    }
    Some(spans)
}

const JQ_FNS: [&[u8]; 8] = [
    b"test", b"match", b"capture", b"scan", b"sub", b"gsub", b"split", b"splits",
];

fn jq_regex_ranges(s: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    let mut i = 0;
    let read_str = |i: &mut usize| -> Option<(usize, usize)> {
        // `*i` is just past the opening quote.
        let start = *i;
        while *i < s.len() {
            match s[*i] {
                b'\\' => *i += 2,
                b'"' => {
                    let end = *i;
                    *i += 1;
                    return Some((start, end));
                }
                _ => *i += 1,
            }
        }
        None
    };
    while i < s.len() {
        let c = s[i];
        if c == b'"' {
            i += 1;
            read_str(&mut i)?;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_') {
                i += 1;
            }
            let prev_ok = st == 0 || !matches!(s[st - 1], b'.' | b'$');
            if prev_ok && JQ_FNS.contains(&&s[st..i]) {
                let mut j = i;
                skip_ws(s, &mut j);
                if s.get(j) == Some(&b'(') {
                    j += 1;
                    skip_ws(s, &mut j);
                    if s.get(j) == Some(&b'"') {
                        j += 1;
                        let range = read_str(&mut j)?;
                        // One-argument `split("x")` is a literal separator, not
                        // a regex; only `split(str; flags)` is.
                        let is_regex = if &s[st..i] == b"split" {
                            let mut k = j;
                            skip_ws(s, &mut k);
                            s.get(k) == Some(&b';')
                        } else {
                            true
                        };
                        if is_regex {
                            out.push(range);
                        }
                        i = j;
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    Some(out)
}
