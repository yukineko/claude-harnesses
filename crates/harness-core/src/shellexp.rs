//! Structural ban on variable expansion / substitution in issued shell commands.
//!
//! User ruling 2026-12-01: 「いいかげん、変数展開するスクリプトを発行することを
//! 仕組みから阻止するようにせよ」 — chosen scope 「自前変数+置換を禁止」, verdict
//! `Deny`. The motivation is twofold and both halves are fail-open families:
//!
//! * blastguard tried to *resolve* shell variables (track every rebinding
//!   between assignment and use) and lost: backlog 48bf8ea5 records six rounds
//!   of patching that never closed the rebind families.
//! * donegate scopes its checks to the files this session wrote, recovered
//!   from the Bash command lines in the transcript
//!   ([`crate::attribution`]). A command whose write target is `$W/x` or
//!   `cd $W && …` names no path, so the scope falls back to every changed file
//!   in the tree and the gate demands checks for other sessions' work.
//!
//! Instead of resolving variables, the command may not contain them. A command
//! that passes [`scan_command`] has every path spelled literally, except for a
//! fixed allowlist of environment variables ([`ALLOWED_VARS`]) whose value the
//! command itself provably does not rebind.
//!
//! # The rule ([`scan_command`])
//!
//! `Forbidden` when ANY of the following holds; otherwise `Clean`.
//!
//! 1. **`$`-forms, anywhere in the raw text.** Quoting is NOT honoured for
//!    these: a single-quoted `'$X'` can be expanded by an inner shell
//!    (`bash -c`, `ssh host '…'`, `python3 -c 'os.system("… $X")'`,
//!    `sed`/`awk` scripts aside), so the raw text is scanned, including
//!    single-quoted spans, double-quoted spans, comments, backslash-escaped
//!    `\$`, and heredoc bodies (quoted delimiter or not). At each `$`:
//!    * `$(` — command substitution, and `$((` arithmetic: Forbidden.
//!    * `$'` and `$"` — ANSI-C / locale quoting: Forbidden (they can spell
//!      any name without the name appearing in the text).
//!    * `$NAME` (`NAME` = maximal `[A-Za-z_][A-Za-z0-9_]*`): Forbidden unless
//!      `NAME` is in [`ALLOWED_VARS`].
//!    * `$` followed by a digit or one of `@ * # $ ! - _`: Forbidden
//!      (positional / special parameters; `set --` can bind `$1`).
//!    * `$?`: allowed.
//!    * `${`: allowed only in exactly the forms `${NAME}` with `NAME` in
//!      [`ALLOWED_VARS`], `${?}`, and `${PIPESTATUS[i]}` where `i` is one or
//!      more ASCII digits, `@` or `*`. Every other `${…}` (operators such as
//!      `${HOME:-x}` / `${HOME:=x}`, `${#X}`, `${!X}`, an unterminated `${`)
//!      is Forbidden.
//!    * `$` followed by anything else (whitespace, end of text, `/`, `.`,
//!      `)`, `]`, `|`, `'` is covered above, …) is a literal dollar: allowed.
//! 2. **Backticks.** A `` ` `` is Forbidden when it is in a context this shell
//!    expands: unquoted text, double-quoted text, or the body of a heredoc
//!    whose delimiter is unquoted. A backslash-escaped `` \` `` in those
//!    contexts is still Forbidden (an inner shell may unescape it). A backtick
//!    inside single quotes or inside a quoted-delimiter heredoc body
//!    (`<<'EOF'`, `<<"EOF"`, `<<\EOF`, `<<E"O"F`) is literal and allowed —
//!    UNLESS the command contains a shell re-entry word (see 4), in which case
//!    every backtick anywhere is Forbidden.
//! 3. **Process substitution.** `<(` or `>(` in unquoted text: Forbidden.
//! 4. **Shell re-entry words** (only affect rule 2): `bash sh zsh dash ksh mksh
//!    busybox eval source ssh su watch parallel tmux screen script`, matched as
//!    a whole word whose preceding character is not one of `[A-Za-z0-9_.-]`
//!    (so `/bin/bash` and `env sh` match, `foo.sh` and `~/.bashrc` do not) and
//!    whose following character is not one of `[A-Za-z0-9_-]`; and the `.`
//!    builtin (a `.` that is the first word of a line or follows `;`, `&`,
//!    `|`, `(`, then whitespace).
//! 5. **Rebinding an allowed name.** Applies only when the text contains at
//!    least one allowed expansion of a name in [`ALLOWED_VARS`] (rule 1 let
//!    it through). Let *normalized* be the raw text with every `'`, `"` and
//!    `\` removed. Forbidden if, in *normalized*:
//!    * that name occurs as a whole word (neighbours not `[A-Za-z0-9_]`) at a
//!      position NOT immediately preceded by `$` or `${` — e.g. `HOME=/x`,
//!      `export HOME`, `read HOME`, `for HOME in`, `declare -n r=HOME`,
//!      `env HOME=/x`, `HO""ME=/x`;
//!    * the whole word `IFS` occurs (word splitting of the expansion);
//!    * a brace expansion `{…,…}` or `{…..…}` occurs (a token of the shape
//!      `{` + non-space non-brace chars containing `,` or `..` + `}`), since
//!      `{HO,}ME` spells the name.
//!
//!    `$?` alone does not trigger this rule.
//! 6. **Cannot lex.** An unterminated single or double quote: Forbidden
//!    (cannot determine the contexts of rule 2). A heredoc whose terminator
//!    line never appears extends to the end of the text (bash's behaviour)
//!    and is not by itself Forbidden.
//!
//! Known limitation (not covered, stated so no reader assumes it is): a name
//! formed by pathname expansion against a file that already exists
//! (`declare H*=x` matching a file literally named `HOME=x`), and the contents
//! of a script FILE the command executes (`bash ./run.sh`) — only the command
//! text is inspected.
//!
//! # [`expand_home`]
//!
//! For readers of already-issued commands (attribution): returns the command
//! with every `$HOME` / `${HOME}` that this shell expands (i.e. NOT inside
//! single quotes, NOT inside a quoted-delimiter heredoc body) replaced by
//! `home`. `$HOME` inside single quotes is left untouched (it is literal text
//! for this shell). Returns `None` — meaning "cannot rewrite, treat the
//! command as before" — when [`scan_command`] is not `Clean`, or `home` is
//! not absolute, is `/` alone, or contains a character outside
//! `[A-Za-z0-9_./-]`. A clean command with no `$HOME` is returned unchanged
//! (`Some`).
//!
//! Tilde (added 2026-12-01, same ruling: a `cd ~/…` made donegate unable to
//! attribute a session's writes): an UNQUOTED `~` (unquoted text only — not
//! inside single or double quotes, not in a heredoc body, not backslash-escaped)
//! that starts a word — it is the first byte of the text or follows whitespace
//! or one of `; & | (` — and is followed by `/`, whitespace, one of `; & | )`,
//! or the end of the text, is replaced by `home` (bash's tilde expansion). A
//! `~` followed by anything else (`~user`, `~+`, `~-`, `~1`) or not at a word
//! start (`a~/b`, `X=~/b`) is left untouched. Tilde does not affect
//! [`scan_command`] (it is not a variable expansion).

/// Environment variables whose expansion stays allowed (their value is fixed
/// by the environment, not by the command, provided rule 5 holds).
pub const ALLOWED_VARS: [&str; 4] = ["HOME", "PWD", "PIPESTATUS", "CLAUDE_CODE_SESSION_ID"];

/// Verdict of [`scan_command`]. No `Default`, no `From<bool>`: the absence of
/// a scan must not read as `Clean`.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scan {
    /// No forbidden expansion / substitution.
    Clean,
    /// Forbidden; the string names the offending construct for the agent.
    Forbidden(String),
}

/// Shell words that re-run their argument text through a shell (rule 4).
const REENTRY_WORDS: [&str; 16] = [
    "bash", "sh", "zsh", "dash", "ksh", "mksh", "busybox", "eval", "source", "ssh", "su", "watch",
    "parallel", "tmux", "screen", "script",
];

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// What one `$` at a position of the raw text is (rule 1).
enum Dollar {
    /// Not an expansion: a literal dollar sign.
    Literal,
    /// An allowed expansion; `name` is the allowed variable (None for `$?`),
    /// `end` the byte index just past it.
    Allowed {
        name: Option<&'static str>,
        end: usize,
    },
    Forbidden(String),
}

fn allowed_name(n: &str) -> Option<&'static str> {
    ALLOWED_VARS.iter().copied().find(|a| *a == n)
}

fn dollar_at(b: &[u8], i: usize) -> Dollar {
    let Some(&c) = b.get(i + 1) else {
        return Dollar::Literal;
    };
    match c {
        b'(' => Dollar::Forbidden("command/arithmetic substitution `$(`".into()),
        b'\'' | b'"' => Dollar::Forbidden("ANSI-C/locale quoting `$'…'` / `$\"…\"`".into()),
        b'?' => Dollar::Allowed {
            name: None,
            end: i + 2,
        },
        b'{' => {
            let rest = &b[i + 2..];
            let Some(close) = rest.iter().position(|&x| x == b'}') else {
                return Dollar::Forbidden("unterminated `${`".into());
            };
            let inner = String::from_utf8_lossy(&rest[..close]).into_owned();
            let end = i + 2 + close + 1;
            if inner == "?" {
                return Dollar::Allowed { name: None, end };
            }
            if let Some(n) = allowed_name(&inner) {
                return Dollar::Allowed { name: Some(n), end };
            }
            if let Some(idx) = inner
                .strip_prefix("PIPESTATUS[")
                .and_then(|s| s.strip_suffix(']'))
            {
                let ok = idx == "@"
                    || idx == "*"
                    || (!idx.is_empty() && idx.bytes().all(|d| d.is_ascii_digit()));
                if ok {
                    return Dollar::Allowed {
                        name: Some("PIPESTATUS"),
                        end,
                    };
                }
            }
            Dollar::Forbidden(format!("parameter expansion `${{{inner}}}`"))
        }
        c if is_name_start(c) => {
            let mut j = i + 1;
            while j < b.len() && is_name_char(b[j]) {
                j += 1;
            }
            let name = String::from_utf8_lossy(&b[i + 1..j]).into_owned();
            match allowed_name(&name) {
                Some(n) => Dollar::Allowed {
                    name: Some(n),
                    end: j,
                },
                None => Dollar::Forbidden(format!("variable expansion `${name}`")),
            }
        }
        c if c.is_ascii_digit() || b"@*#$!-".contains(&c) => {
            Dollar::Forbidden(format!("positional/special parameter `${}`", c as char))
        }
        _ => Dollar::Literal,
    }
}

/// Lexical context of one byte of the command (rule 2, 3 and [`expand_home`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctx {
    Normal,
    Single,
    Double,
    Comment,
    HeredocQuoted,
    HeredocUnquoted,
}

impl Ctx {
    /// This shell expands `$`/backticks here.
    fn expanding(self) -> bool {
        matches!(self, Ctx::Normal | Ctx::Double | Ctx::HeredocUnquoted)
    }
}

struct Lexed {
    ctx: Vec<Ctx>,
    /// The byte is preceded by a backslash that escapes it in its context.
    escaped: Vec<bool>,
}

struct PendingDoc {
    delim: String,
    quoted: bool,
    strip_tabs: bool,
}

fn word_boundary_before(b: &[u8], i: usize) -> bool {
    i == 0
        || matches!(
            b[i - 1],
            b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>'
        )
}

/// Parse the heredoc operator whose `<<` starts at `i` (already known not to be
/// `<<<`). Returns the pending doc; the main loop keeps lexing the delimiter
/// word itself normally.
fn heredoc_at(b: &[u8], i: usize) -> Option<PendingDoc> {
    let mut j = i + 2;
    let strip_tabs = b.get(j) == Some(&b'-');
    if strip_tabs {
        j += 1;
    }
    while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
        j += 1;
    }
    let mut delim = Vec::new();
    let mut quoted = false;
    let mut q: Option<u8> = None;
    while j < b.len() {
        let c = b[j];
        match q {
            Some(qc) => {
                if c == qc {
                    q = None;
                } else {
                    delim.push(c);
                }
            }
            None => {
                if c == b'\'' || c == b'"' {
                    quoted = true;
                    q = Some(c);
                } else if c == b'\\' {
                    quoted = true;
                    if let Some(&n) = b.get(j + 1) {
                        delim.push(n);
                        j += 1;
                    }
                } else if c.is_ascii_whitespace() || b";&|()<>".contains(&c) {
                    break;
                } else {
                    delim.push(c);
                }
            }
        }
        j += 1;
    }
    if delim.is_empty() {
        return None;
    }
    Some(PendingDoc {
        delim: String::from_utf8_lossy(&delim).into_owned(),
        quoted,
        strip_tabs,
    })
}

/// Lex `command` into per-byte contexts. `None` when a quote is unterminated
/// (rule 6).
fn lex(command: &str) -> Option<Lexed> {
    let b = command.as_bytes();
    let n = b.len();
    let mut ctx = vec![Ctx::Normal; n];
    let mut escaped = vec![false; n];
    let mut pending: Vec<PendingDoc> = Vec::new();
    let mut i = 0;
    while i < n {
        let c = b[i];
        match c {
            b'\\' => {
                ctx[i] = Ctx::Normal;
                if i + 1 < n {
                    ctx[i + 1] = Ctx::Normal;
                    escaped[i + 1] = true;
                    // A backslash-newline is a line continuation, not a newline.
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'\'' => {
                let close = b[i + 1..].iter().position(|&x| x == b'\'')? + i + 1;
                ctx[i..=close].fill(Ctx::Single);
                i = close + 1;
            }
            b'"' => {
                let mut j = i + 1;
                loop {
                    if j >= n {
                        return None;
                    }
                    match b[j] {
                        b'\\' if j + 1 < n => {
                            ctx[j] = Ctx::Double;
                            ctx[j + 1] = Ctx::Double;
                            if b"$`\"\\\n".contains(&b[j + 1]) {
                                escaped[j + 1] = true;
                            }
                            j += 2;
                            continue;
                        }
                        b'"' => break,
                        _ => {}
                    }
                    ctx[j] = Ctx::Double;
                    j += 1;
                }
                ctx[i] = Ctx::Double;
                ctx[j] = Ctx::Double;
                i = j + 1;
            }
            b'#' if word_boundary_before(b, i) => {
                while i < n && b[i] != b'\n' {
                    ctx[i] = Ctx::Comment;
                    i += 1;
                }
            }
            b'<' if b.get(i + 1) == Some(&b'<')
                && b.get(i + 2) != Some(&b'<')
                && (i == 0 || b[i - 1] != b'<') =>
            {
                if let Some(doc) = heredoc_at(b, i) {
                    pending.push(doc);
                }
                i += 2;
            }
            b'\n' if !pending.is_empty() => {
                i += 1;
                for doc in pending.drain(..) {
                    let body_ctx = if doc.quoted {
                        Ctx::HeredocQuoted
                    } else {
                        Ctx::HeredocUnquoted
                    };
                    while i < n {
                        let line_end = b[i..].iter().position(|&x| x == b'\n').map_or(n, |p| i + p);
                        let line = &command[i..line_end];
                        let cmp = if doc.strip_tabs {
                            line.trim_start_matches('\t')
                        } else {
                            line
                        };
                        let is_term = cmp == doc.delim;
                        let mut k = i;
                        while k < line_end {
                            ctx[k] = if is_term {
                                Ctx::HeredocQuoted
                            } else {
                                body_ctx
                            };
                            if !is_term && !doc.quoted && b[k] == b'\\' && k + 1 < line_end {
                                if b"$`\\".contains(&b[k + 1]) {
                                    escaped[k + 1] = true;
                                }
                                ctx[k + 1] = body_ctx;
                                k += 2;
                                continue;
                            }
                            k += 1;
                        }
                        i = if line_end < n { line_end + 1 } else { n };
                        if is_term {
                            break;
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    Some(Lexed { ctx, escaped })
}

/// Rule 4: does the text contain a shell re-entry word?
fn has_reentry_word(command: &str) -> bool {
    let b = command.as_bytes();
    for w in REENTRY_WORDS {
        let wb = w.as_bytes();
        let mut from = 0;
        while let Some(p) = command[from..].find(w) {
            let s = from + p;
            let e = s + wb.len();
            let before_ok =
                s == 0 || !(is_name_char(b[s - 1]) || b[s - 1] == b'.' || b[s - 1] == b'-');
            let after_ok = e >= b.len() || !(is_name_char(b[e]) || b[e] == b'-');
            if before_ok && after_ok {
                return true;
            }
            from = s + 1;
        }
    }
    // The `.` builtin: first word of a line or after `;&|(`, then whitespace.
    for (i, &c) in b.iter().enumerate() {
        if c != b'.' || !matches!(b.get(i + 1), Some(b' ' | b'\t')) {
            continue;
        }
        let mut k = i;
        while k > 0 && (b[k - 1] == b' ' || b[k - 1] == b'\t') {
            k -= 1;
        }
        if k == 0 || matches!(b[k - 1], b'\n' | b';' | b'&' | b'|' | b'(') {
            return true;
        }
    }
    false
}

/// Rule 5 on the normalized text, for the allowed names actually expanded.
fn rebinds(command: &str, names: &[&'static str]) -> Option<String> {
    let norm: String = command
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '\\'))
        .collect();
    let b = norm.as_bytes();
    let whole_word_at = |s: usize, len: usize| {
        (s == 0 || !is_name_char(b[s - 1])) && (s + len >= b.len() || !is_name_char(b[s + len]))
    };
    let mut check = names.to_vec();
    check.sort_unstable();
    check.dedup();
    for name in check {
        let mut from = 0;
        while let Some(p) = norm[from..].find(name) {
            let s = from + p;
            if whole_word_at(s, name.len()) {
                let by_dollar = (s >= 1 && b[s - 1] == b'$') || (s >= 2 && &b[s - 2..s] == b"${");
                if !by_dollar {
                    return Some(format!(
                        "`{name}` is expanded but also named elsewhere in the command (may be rebound)"
                    ));
                }
            }
            from = s + 1;
        }
    }
    let mut from = 0;
    while let Some(p) = norm[from..].find("IFS") {
        let s = from + p;
        if whole_word_at(s, 3) {
            return Some("`IFS` is named while an allowed variable is expanded".into());
        }
        from = s + 1;
    }
    // Brace expansion `{…,…}` / `{…..…}`.
    for (s, &c) in b.iter().enumerate() {
        if c != b'{' {
            continue;
        }
        let mut j = s + 1;
        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'{' && b[j] != b'}' {
            j += 1;
        }
        if j < b.len() && b[j] == b'}' {
            let inner = &norm[s + 1..j];
            if inner.contains(',') || inner.contains("..") {
                return Some(format!(
                    "brace expansion `{{{inner}}}` while an allowed variable is expanded"
                ));
            }
        }
    }
    None
}

/// See the module documentation for the exact rule.
pub fn scan_command(command: &str) -> Scan {
    let b = command.as_bytes();
    let mut names: Vec<&'static str> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            match dollar_at(b, i) {
                Dollar::Forbidden(r) => return Scan::Forbidden(r),
                Dollar::Allowed { name, end } => {
                    names.extend(name);
                    i = end;
                    continue;
                }
                Dollar::Literal => {}
            }
        }
        i += 1;
    }
    let Some(lexed) = lex(command) else {
        return Scan::Forbidden("unterminated quote: cannot determine quoting contexts".into());
    };
    let reentry = has_reentry_word(command);
    for (k, &c) in b.iter().enumerate() {
        if c == b'`' && (reentry || lexed.ctx[k].expanding()) {
            return Scan::Forbidden("command substitution with backticks".into());
        }
        if (c == b'<' || c == b'>')
            && b.get(k + 1) == Some(&b'(')
            && matches!(lexed.ctx[k], Ctx::Normal | Ctx::HeredocUnquoted)
            && !lexed.escaped[k]
        {
            return Scan::Forbidden(format!("process substitution `{}(`", c as char));
        }
    }
    if !names.is_empty() {
        if let Some(r) = rebinds(command, &names) {
            return Scan::Forbidden(r);
        }
    }
    Scan::Clean
}

fn plain_home(home: &str) -> bool {
    home.starts_with('/')
        && home != "/"
        && home
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
}

/// An unquoted word-leading `~` that bash replaces by `$HOME` (module doc,
/// "Tilde").
fn tilde_expands(b: &[u8], lexed: &Lexed, i: usize) -> bool {
    lexed.ctx[i] == Ctx::Normal
        && !lexed.escaped[i]
        && (i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'('))
        && b.get(i + 1)
            .is_none_or(|&c| matches!(c, b'/' | b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b')'))
}

/// See the module documentation for the exact contract.
pub fn expand_home(command: &str, home: &str) -> Option<String> {
    if scan_command(command) != Scan::Clean || !plain_home(home) {
        return None;
    }
    let lexed = lex(command)?;
    let b = command.as_bytes();
    let mut out = String::with_capacity(command.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'~' && tilde_expands(b, &lexed, i) {
            out.push_str(&command[last..i]);
            out.push_str(home);
            last = i + 1;
            i += 1;
            continue;
        }
        if b[i] == b'$' && lexed.ctx[i].expanding() && !lexed.escaped[i] {
            let end = if command[i + 1..].starts_with("{HOME}") {
                Some(i + 7)
            } else if command[i + 1..].starts_with("HOME")
                && b.get(i + 5).is_none_or(|&c| !is_name_char(c))
            {
                Some(i + 5)
            } else {
                None
            };
            if let Some(end) = end {
                out.push_str(&command[last..i]);
                out.push_str(home);
                last = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&command[last..]);
    Some(out)
}
