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
//! Instead of resolving variables, the command may not contain a `$` at all.
//!
//! # Ruling 2026-12-04 (supersedes the 2026-12-01 allowlist)
//!
//! User ruling 2026-12-04, after seeing an enumeration of the remaining
//! `$`-bearing shapes, chose 「例外なし(全部Deny)」: **every `$` in a Bash
//! command is Forbidden**, with exactly one exception — a `$` that is part of a
//! regular-expression pattern handed to a regex consumer. The former allowlist
//! (`$HOME`, `$PWD`, `$CLAUDE_CODE_SESSION_ID`, `$?`, `${PIPESTATUS[i]}`),
//! the `ALLOWED_VARS` constant and the old rule 5 (rebinding an allowed name)
//! are removed: with no allowed expansion there is nothing to rebind.
//! `\$` inside double quotes, `$` inside single-quoted non-regex text, heredoc
//! bodies and commit-message text are all Forbidden.
//!
//! The exemption is decided by a parser, never by scanning the raw line
//! (see the `regex_exempt` submodule): the command is split into shell words
//! with quote tracking, grouped into simple commands, and only a recognised
//! consumer in command position has its arguments parsed:
//!
//! * `grep` / `egrep` / `rg` / `git grep`: the `-e PATTERN` / `--regexp`
//!   values, else the first non-option argument. `fgrep` and `-F` /
//!   `--fixed-strings` are NOT consumers (a `$` there is a literal).
//! * `sed`: the `/re/` (or `\cREc`) address and the pattern part of `s/re/…/`.
//!   Replacement text, the `$` last-line address and other script parts are
//!   not regex.
//! * `awk`: `/re/` literals. `perl`: `m//`, `s///`, `qr//`, bare `//`.
//!   `jq`: the first string argument of `test` / `match` / `capture` / `scan` /
//!   `sub` / `gsub` / `splits`, and `split` only in its two-argument form
//!   (one-argument `split("x$")` is a literal separator: Forbidden).
//!   `[[ x =~ re ]]`: the right-hand side.
//!   A path-qualified consumer counts only from `/usr/bin`, `/bin`,
//!   `/usr/local/bin` or `/opt/homebrew/bin` (`/usr/bin/grep` yes, `/tmp/grep`
//!   and `./grep` no); `git grep` is also found after git global options
//!   (`git -C d grep`).
//!
//! Fail closed: if the consumer's arguments cannot be parsed (unknown option,
//! unterminated construct, ambiguous BSD `sed -i SUFFIX`, ...) no `$` of that
//! command is exempt. Even inside a regex span a `$` is exempt only when it
//! cannot start a shell expansion or interpolation: it is not backslash-escaped
//! by the shell, is not followed by a raw quote in unquoted context (`$'…'` is
//! ANSI-C quoting there), and within the regex it is the last byte or is
//! followed by `)`, `|`, `\` or whitespace; and, unless inside single quotes,
//! the raw byte after it is literal for the shell (end, whitespace, a closing
//! `"`, or one of `/ | , : ) } ] > % ; & <`, or a backslash that is not part
//! of a backslash-newline line continuation, which the shell deletes so the
//! `$` would join the next line's byte; `~` is NOT literal because zsh expands
//! `$~NAME`), so a custom delimiter such as
//! `s(x$(id)(y(` or `s#x$#y#` is Forbidden. Tokenization, not text, tells
//! `grep -E '^foo$' x` (a regex `$` then a closing quote) from ANSI-C `$'…'`.
//!
//! # The rule ([`scan_command`])
//!
//! `Forbidden` when ANY of the following holds; otherwise `Clean`.
//!
//! 1. **Any `$` that is not a regex `$`** (previous section), wherever it
//!    appears in the raw text: unquoted, single- or double-quoted, escaped,
//!    in comments or heredoc bodies.
//! 2. **Backticks.** A `` ` `` is Forbidden in EVERY context except (a) inside
//!    a single-quoted string (but NOT when that string is an operand of an
//!    arithmetic-evaluation context — `[[ … -eq|-ne|-lt|-le|-gt|-ge|-v … ]]`,
//!    `let`/`integer`, `declare|typeset|local -i`, where bash re-evaluates an
//!    array subscript inside the string; ruling 2026-12-05, see
//!    `single_quoted_backtick_in_arith`; an unterminated `[[` fails closed) and (b) inside the body of a heredoc whose
//!    delimiter is quoted (`<<'EOF'`, `<<"EOF"`, `<<\EOF`, `<<E"O"F`) and
//!    whose opener the lexer recognised unambiguously. Comments, double
//!    quotes, `\``, unquoted heredoc bodies and `((`..`))` spans are all
//!    Forbidden (a `#` comment containing a backtick is Forbidden: accepted
//!    cost, consistent with `$` in comments). If the command contains a shell
//!    re-entry word (see 4), every backtick anywhere is Forbidden.
//! 3. **Process substitution.** `<(` and `>(` (and zsh `=(cmd)`, where the
//!    `=` begins a word or directly follows another word-initial `=`; `a=(x)`
//!    and `a==b` are not matches) are Forbidden in every context except (a)
//!    and (b) of rule 2 and inside double quotes, where bash and zsh print
//!    them literally (ruling 2026-12-04; unlike backticks, which expand there).
//!
//! Rules 2 and 3 are judged on the continuation-joined text: backslash-newline
//! pairs the shell deletes (unquoted / double-quoted, unescaped backslash;
//! not single quotes, comments or heredoc bodies) are spliced out before
//! lexing, iterating to a fixed point, so `(\<LF>(`, `<\<LF><` and
//! `<<E\<LF>OF` are seen as the shell sees them. Non-convergence is
//! Forbidden.
//! 4. **Shell re-entry words** (only affect rule 2): `bash sh zsh dash ksh mksh
//!    busybox eval source ssh su watch parallel tmux screen script`, matched as
//!    a whole word whose preceding character is not one of `[A-Za-z0-9_.-]`
//!    (so `/bin/bash` and `env sh` match, `foo.sh` and `~/.bashrc` do not) and
//!    whose following character is not one of `[A-Za-z0-9_-]`; and the `.`
//!    builtin (a `.` that is the first word of a line or follows `;`, `&`,
//!    `|`, `(`, then whitespace).
//! 5. **Cannot lex.** An unterminated single or double quote: Forbidden
//!    (cannot determine the contexts of rule 2). A heredoc whose terminator
//!    line never appears extends to the end of the text (bash's behaviour)
//!    and is not by itself Forbidden. A `<<` whose delimiter is empty
//!    (`<<''`, `<<""`) or otherwise undeterminable: Forbidden (the structure
//!    of the following lines is unknown). Delimiter quote removal follows the
//!    shell: inside double quotes `\"`, `\\`, `\$`, `` \` `` lose the backslash
//!    and backslash-newline is deleted.
//!
//! `((` is decided structurally, not by two readings: bash's own test is that
//! the paren matching the SECOND `(` is immediately followed by the `)` that
//! closes the first; then it is an arithmetic command, and its whole span is
//! opaque code — no quotes, comments
//! or heredocs are recognised inside, so a backtick there is never literal and
//! `<<` is a shift. Anything else (`(( : #'` .. `) )`, unbalanced) is two
//! ordinary parens, i.e. nested subshells, lexed normally.
//! Continuation joining removes ONE pair per round (the leftmost eligible,
//! whose context depends only on the final text before it) and re-lexes, so a
//! splice that changes how later text lexes (a split heredoc opener) is never
//! applied under a stale classification; unquoted-heredoc bodies take part
//! (the shell deletes backslash-newline before the terminator check).
//!
//! Comment and heredoc recognition: a `#` starts a comment only at a word
//! boundary, and a boundary byte (space, `;`, `|`, `&`, `(`, `)`, `<`, `>`)
//! escaped by an odd run of backslashes is a word byte, not a boundary
//! (`echo a\ #` + backtick is still scanned as code).
//!
//! # [`expand_home`]
//!
//! For readers of already-issued commands (attribution): returns the command
//! with tilde expansion applied. Since ruling 2026-12-04 `$HOME` / `${HOME}`
//! are no longer rewritten: [`scan_command`] forbids them, so a command
//! containing one yields `None` ("cannot rewrite, treat the command as
//! before"), as does a `home` that is not absolute, is `/` alone, or contains
//! a character outside `[A-Za-z0-9_./-]`. A clean command with no tilde is
//! returned unchanged (`Some`).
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

mod regex_exempt;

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ctx {
    Normal,
    Single,
    Double,
    Comment,
    HeredocQuoted,
    HeredocUnquoted,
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
    // Look through backslash-newline line continuations (the shell deletes
    // them), so `x\<LF>#` is still the middle of a word, not a comment start.
    let mut i = i;
    while i >= 2 && b[i - 1] == b'\n' && b[i - 2] == b'\\' {
        let run = b[..i - 1].iter().rev().take_while(|&&c| c == b'\\').count();
        if run % 2 == 0 {
            break;
        }
        i -= 2;
    }
    if i == 0 {
        return true;
    }
    if !matches!(
        b[i - 1],
        b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>'
    ) {
        return false;
    }
    // A boundary byte escaped by an odd run of backslashes is a word byte
    // (`echo a\ #x`): the `#` does not start a comment.
    let run = b[..i - 1].iter().rev().take_while(|&&c| c == b'\\').count();
    run % 2 == 0
}

/// End (exclusive) of the arithmetic span opened by the `((` at `i`, or `None`
/// when `((` is not an arithmetic command. bash's test (parse_arith_cmd): the
/// paren matching the SECOND `(` (parens counted, quoted spans skipped) must
/// be immediately followed by the `)` that closes the first. Otherwise bash
/// re-reads `((` as nested subshells (`(( : #'` .. `) )`, `(( a ) ; : # (b))`),
/// and so does the lexer.
fn arith_end(b: &[u8], i: usize) -> Option<usize> {
    let n = b.len();
    let mut depth = 0usize;
    let mut j = i;
    while j < n {
        match b[j] {
            b'\\' => j += 1,
            b'\'' | b'"' => {
                let q = b[j];
                j += 1;
                while j < n && b[j] != q {
                    if q == b'"' && b[j] == b'\\' {
                        j += 1;
                    }
                    j += 1;
                }
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 1 {
                    // The paren matching the SECOND `(` just closed (depth
                    // first returns to 1 exactly there). bash's own test:
                    // arithmetic iff the very next byte is the `)` closing
                    // the first `(`.
                    return (b.get(j + 1) == Some(&b')')).then_some(j + 2);
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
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
                } else if qc == b'"' && c == b'\\' && b.get(j + 1) == Some(&b'\n') {
                    // Line continuation inside double quotes: deleted.
                    j += 1;
                } else if qc == b'"'
                    && c == b'\\'
                    && matches!(b.get(j + 1), Some(b'$' | b'`' | b'"' | b'\\'))
                {
                    // Quote removal: `\"` `\\` `\$` `\`` lose the backslash.
                    delim.push(b[j + 1]);
                    j += 1;
                } else {
                    delim.push(c);
                }
            }
            None => {
                if c == b'\\' && b.get(j + 1) == Some(&b'\n') {
                    // Line continuation: deleted, not a quoting backslash.
                    j += 1;
                } else if c == b'\'' || c == b'"' {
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
/// or a heredoc delimiter cannot be determined (rule 5).
///
/// `((` is decided structurally by [`arith_end`]: a balanced `((`..`))` with
/// adjacent closing parens is an arithmetic command, whose whole span is
/// opaque code (every byte `Normal`: no quotes, comments, heredocs or
/// literal exemptions inside, because arithmetic text undergoes expansion
/// like double-quoted text). Anything else is two ordinary parens (nested
/// subshells).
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
            b'(' if b.get(i + 1) == Some(&b'(') => {
                // Arithmetic span: opaque code (ctx stays Normal). Otherwise
                // `((` is two ordinary parens.
                i = arith_end(b, i).unwrap_or(i + 1);
            }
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
                // A `<<` whose delimiter cannot be determined (empty, e.g.
                // `<<''`) leaves the following lines' structure unknown:
                // cannot lex -> the caller resolves to Forbidden.
                pending.push(heredoc_at(b, i)?);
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

/// Human-readable name of the construct a forbidden `$` starts.
fn describe_dollar(b: &[u8], i: usize) -> String {
    let what = match b.get(i + 1).copied() {
        Some(b'(') => "command/arithmetic substitution `$(`".to_string(),
        Some(b'\'' | b'"') => {
            "a `$` directly before a quote (ANSI-C/locale quoting when unquoted, otherwise a literal `$` that is not part of a regex pattern)".to_string()
        }
        Some(b'{') => "parameter expansion `${`".to_string(),
        Some(c) if is_name_start(c) => {
            let mut j = i + 1;
            while j < b.len() && is_name_char(b[j]) {
                j += 1;
            }
            format!(
                "variable expansion `${}`",
                String::from_utf8_lossy(&b[i + 1..j])
            )
        }
        Some(c) if c.is_ascii_digit() || b"@*#$!-?".contains(&c) => {
            format!("positional/special parameter `${}`", c as char)
        }
        _ => "a `$` that is not part of a regex pattern".to_string(),
    };
    format!("{what} (ruling 2026-12-04: every `$` outside a regex pattern given to a regex consumer is forbidden)")
}

/// One shell word (or a command separator) of the joined command text.
#[derive(Clone, Copy)]
enum Tok {
    /// Byte range `[s, e)` of a word; `plain` = every byte is unquoted,
    /// unescaped `Ctx::Normal`.
    Word { s: usize, e: usize, plain: bool },
    /// `;` `&` `|` newline `(` `)` in `Normal` context.
    Sep,
}

fn tokenize(jb: &[u8], lex: &Lexed) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut cur: Option<(usize, bool)> = None; // (start, plain)
    let mut end = 0;
    let flush = |cur: &mut Option<(usize, bool)>, end: usize, toks: &mut Vec<Tok>| {
        if let Some((s, plain)) = cur.take() {
            toks.push(Tok::Word { s, e: end, plain });
        }
    };
    for (k, &c) in jb.iter().enumerate() {
        let cx = lex.ctx[k];
        if matches!(cx, Ctx::Comment | Ctx::HeredocQuoted | Ctx::HeredocUnquoted) {
            flush(&mut cur, end, &mut toks);
            continue;
        }
        let bare = cx == Ctx::Normal && !lex.escaped[k];
        if bare && matches!(c, b';' | b'&' | b'|' | b'\n' | b'(' | b')') {
            flush(&mut cur, end, &mut toks);
            toks.push(Tok::Sep);
        } else if bare && matches!(c, b' ' | b'\t') {
            flush(&mut cur, end, &mut toks);
        } else {
            let plain_byte = bare && c != b'\'' && c != b'"' && c != b'\\';
            match &mut cur {
                Some((_, p)) => *p &= plain_byte,
                None => cur = Some((k, plain_byte)),
            }
            end = k + 1;
        }
    }
    flush(&mut cur, end, &mut toks);
    toks
}

/// The word with quote characters and backslashes removed (what the shell
/// would see as the word for command-name purposes; no expansion can occur
/// because every `$` is already Forbidden).
fn dequoted(jb: &[u8], s: usize, e: usize) -> String {
    jb[s..e]
        .iter()
        .filter(|&&c| c != b'\'' && c != b'"' && c != b'\\')
        .map(|&c| c as char)
        .collect()
}

fn has_single_quoted_backtick(jb: &[u8], lex: &Lexed, s: usize, e: usize) -> bool {
    (s..e.min(jb.len())).any(|k| jb[k] == b'`' && lex.ctx[k] == Ctx::Single)
}

/// Ruling 2026-12-05: bash's arithmetic evaluation re-evaluates an array
/// subscript found in a string operand, so a single-quoted backtick is NOT
/// literal in an arithmetic-evaluation context. Recognised structurally, per
/// command: `[[ … -eq|-ne|-lt|-le|-gt|-ge|-v … ]]` (an unterminated `[[` is
/// undetermined → treated as arithmetic), `let`/`integer` arguments, and
/// `declare|typeset|local` with an `-…i…` flag word anywhere in the command.
/// `(( ))` is already opaque to the lexer (backticks there are never
/// literal). Returns true when such a context contains a single-quoted
/// backtick.
///
/// DOES NOT COVER: a plain assignment to a variable declared integer in an
/// earlier command (`declare -i n; n='a[`x`]'`) — not decidable per command.
fn single_quoted_backtick_in_arith(jb: &[u8], lex: &Lexed) -> bool {
    const PREFIX: [&str; 14] = [
        "!", "{", "time", "command", "builtin", "if", "then", "elif", "else", "do", "while",
        "until", "&&", "||",
    ];
    const ARITH_OPS: [&str; 7] = ["-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-v"];
    let toks = tokenize(jb, lex);
    let word = |t: &Tok| match *t {
        Tok::Word { s, e, plain } => Some((s, e, plain)),
        Tok::Sep => None,
    };
    let mut i = 0;
    let mut cmd_pos = true;
    while i < toks.len() {
        let Some((s, e, plain)) = word(&toks[i]) else {
            cmd_pos = true;
            i += 1;
            continue;
        };
        if !cmd_pos {
            i += 1;
            continue;
        }
        let name = dequoted(jb, s, e);
        let is_assign = name.find('=').is_some_and(|p| {
            p > 0
                && name[..p]
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_[]+".contains(&c))
        });
        if PREFIX.contains(&name.as_str()) || is_assign {
            i += 1;
            continue;
        }
        cmd_pos = false;
        if plain && name == "[[" {
            let close = toks[i + 1..]
                .iter()
                .position(|t| matches!(word(t), Some((a, b, true)) if &jb[a..b] == b"]]"));
            let (arith, end) = match close {
                Some(off) => {
                    let rng = &toks[i + 1..i + 1 + off];
                    let arith = rng.iter().filter_map(word).any(|(a, b, p)| {
                        p && ARITH_OPS.contains(&String::from_utf8_lossy(&jb[a..b]).as_ref())
                    });
                    (arith, word(&toks[i + 1 + off]).map_or(jb.len(), |w| w.1))
                }
                None => (true, jb.len()),
            };
            if arith && has_single_quoted_backtick(jb, lex, s, end) {
                return true;
            }
            i += 1;
            continue;
        }
        let seg_end_tok = toks[i..]
            .iter()
            .position(|t| matches!(t, Tok::Sep))
            .map_or(toks.len(), |o| i + o);
        let seg_end = toks[i..seg_end_tok]
            .iter()
            .filter_map(word)
            .next_back()
            .map_or(e, |w| w.1);
        let arith = match name.as_str() {
            "let" | "integer" => true,
            "declare" | "typeset" | "local" => toks[i + 1..seg_end_tok]
                .iter()
                .filter_map(word)
                .any(|(a, b, _)| {
                    let w = dequoted(jb, a, b);
                    w.len() > 1
                        && w.starts_with('-')
                        && w[1..].bytes().all(|c| c.is_ascii_alphabetic())
                        && w.contains('i')
                }),
            _ => false,
        };
        if arith && has_single_quoted_backtick(jb, lex, s, seg_end) {
            return true;
        }
        i += 1;
    }
    false
}

/// See the module documentation for the exact rule.
pub fn scan_command(command: &str) -> Scan {
    let b = command.as_bytes();
    let Some(lexed) = lex(command) else {
        return Scan::Forbidden(
            "unterminated quote or undeterminable heredoc delimiter: cannot determine quoting contexts"
                .into(),
        );
    };
    // Ruling 2026-12-04: every `$` is Forbidden unless the parser in
    // `regex_exempt` proves it is part of a regex pattern given to a regex
    // consumer. Quoting is NOT honoured otherwise (single quotes, heredoc
    // bodies, comments, `\$`): an inner shell can expand them.
    let exempt = regex_exempt::regex_dollar_positions(command, &lexed);
    for (i, &c) in b.iter().enumerate() {
        if c == b'$' && !exempt.get(i).copied().unwrap_or(false) {
            return Scan::Forbidden(describe_dollar(b, i));
        }
    }
    // Backticks and process substitution are judged on the text the shell
    // actually reads: backslash-newline pairs the shell deletes are spliced
    // out first, so `(\<LF>(`, `<\<LF><` and `<<E\<LF>OF` are seen joined.
    let Some(joined) = join_continuations(command) else {
        return Scan::Forbidden(
            "cannot determine line-continuation structure (fail closed)".into(),
        );
    };
    let Some(jlex) = lex(&joined) else {
        return Scan::Forbidden(
            "unterminated quote or undeterminable heredoc delimiter: cannot determine quoting contexts"
                .into(),
        );
    };
    let jb = joined.as_bytes();
    let reentry = has_reentry_word(command) || has_reentry_word(&joined);
    if single_quoted_backtick_in_arith(jb, &jlex) {
        return Scan::Forbidden(
            "backtick inside an arithmetic-evaluation context (`[[ -eq ]]`, `let`, `declare -i`): bash re-evaluates array subscripts"
                .into(),
        );
    }
    for (k, &c) in jb.iter().enumerate() {
        // Only single-quoted text and the body of a quoted-delimiter heredoc
        // whose opener the lexer recognised are literal. Comments, double
        // quotes, escapes and arithmetic spans are NOT exempt: an ambiguous
        // context resolves to Forbidden.
        let literal = matches!(jlex.ctx[k], Ctx::Single | Ctx::HeredocQuoted);
        if c == b'`' && (reentry || !literal) {
            return Scan::Forbidden("command substitution with backticks".into());
        }
        // Process substitution does not happen inside double quotes
        // (observed in bash and zsh), unlike backticks.
        if literal || jlex.ctx[k] == Ctx::Double {
            continue;
        }
        if (c == b'<' || c == b'>') && jb.get(k + 1) == Some(&b'(') {
            return Scan::Forbidden(format!("process substitution `{}(`", c as char));
        }
        if c == b'=' && jb.get(k + 1) == Some(&b'(') && eq_paren_word_start(jb, k) {
            return Scan::Forbidden("zsh `=(` process substitution".into());
        }
    }
    Scan::Clean
}

fn is_word_sep(c: u8) -> bool {
    matches!(
        c,
        b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'{' | b'}' | b'<' | b'>'
    )
}

/// zsh `=(cmd)`: the `=` begins a word, or directly follows another `=` that
/// begins a word. `a=(x)` (array assignment) and `a==b` do not match.
fn eq_paren_word_start(b: &[u8], k: usize) -> bool {
    let starts = |p: usize| p == 0 || is_word_sep(b[p - 1]);
    starts(k) || (b[k - 1] == b'=' && starts(k - 1))
}

/// Remove every backslash-newline pair the shell deletes (an unescaped
/// backslash in unquoted or double-quoted text or an unquoted-delimiter
/// heredoc body; NOT inside single quotes, comments or quoted-delimiter
/// heredoc bodies). Which pairs qualify depends on the lexed contexts, and a
/// splice can change the contexts of everything after it (a split heredoc
/// opener, a split `((`), so ONE pair is removed per round — the leftmost
/// eligible one, whose context depends only on the already-final text before
/// it — and the text is re-lexed. `None` when the round budget is exceeded or
/// the text cannot be lexed (undetermined → the caller resolves to
/// Forbidden).
fn join_continuations(command: &str) -> Option<String> {
    let mut cur = command.to_string();
    for _ in 0..=MAX_CONTINUATIONS {
        let lexed = lex(&cur)?;
        let b = cur.as_bytes();
        let pair = (0..b.len().saturating_sub(1)).find(|&i| {
            b[i] == b'\\'
                && b[i + 1] == b'\n'
                && !lexed.escaped[i]
                && matches!(
                    lexed.ctx[i],
                    Ctx::Normal | Ctx::Double | Ctx::HeredocUnquoted
                )
        });
        let Some(i) = pair else {
            return Some(cur);
        };
        cur.replace_range(i..i + 2, "");
    }
    None
}

/// Round budget of [`join_continuations`] (one continuation per round).
const MAX_CONTINUATIONS: usize = 1024;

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
        i += 1;
    }
    out.push_str(&command[last..]);
    Some(out)
}
