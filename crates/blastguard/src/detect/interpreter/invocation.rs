//! The entry point that judges one code-interpreter invocation
//! ([`analyze_code_interpreter`]): the inline-eval arm (`python3 -c`, `perl -e`,
//! …) and the stdin / substituted-source arm. Kept apart from `interpreter.rs`
//! for the file-size cap; the helpers it calls stay there.

use crate::facts::interpreter::{class, InterpreterFacts};

use super::super::program_shape::{ProgramFeed, Shape};
use super::super::{
    faithful_tail, here_document_delimiter_is_quoted, here_string_operands,
    inline_command_payloads, inline_eval_program_shape, inline_eval_program_word,
    interpreter_payloads_after, interpreter_stdin_operand, is_short_flag, opens_here_document,
    process_substitution_payloads, word_separators_lost, Ctx, Decision,
};
use super::inert_literal::has_dynamic_code_execution;
use super::{
    interpreter_code_verdict, interpreter_edits_in_place, interpreter_eval_flag_letters,
    interpreter_inline_eval_pos, osascript_app_delete, protected_operand_ask, python_file,
    quoted_string_literals, runs_shell_strings, strip_version_suffix, PythonReader,
};

/// The operand that makes an interpreter read its program from STDIN rather
/// than from a file. `python3 -` and `python3 /dev/stdin` execute whatever is
/// piped, here-doc'd or here-string'd in — the same capability as `-c`, which
/// is why leaving these at `Allow` was the mirror fail-open: the `-c` shape was
/// denied while every stdin spelling of it went unjudged.
/// Judge a code-interpreter invocation: `python3`, `perl`, `ruby`, `node`,
/// `php`, `lua`.
///
/// Two shapes reach the same capability — running arbitrary code — and before
/// this function only the first was judged at all:
///
/// 1. **Inline eval** (`python3 -c "…"`): was a flat `Deny` on shape, with the
///    program never read. Now the program is audited; see
///    [`interpreter_code_verdict`].
/// 2. **stdin / substituted source** (`python3 -`, `python3 /dev/stdin`,
///    `python3 - <<EOF`, `python3 <<<"…"`, `python3 <(…)`): every one of these
///    was `Allow`. That is the mirror fail-open — the same file already treats
///    `… | python3` as a code-exec sink in [`stage_is_interpreter_terminal`],
///    so it reached opposite conclusions about the same capability.
///
/// Running a script FILE (`python3 app.py`, `python3 -m http.server`) stays
/// `Allow`: the interpreter is not being handed a program on the command line,
/// and the file's contents are outside what a command-line gate can see. The
/// one exception is an in-place edit (`perl -i -p t.pl <file>`,
/// `ruby -i -n s.rb <file>`): its operands are files it rewrites, so they go
/// through the same [`protected_operand_ask`] check as the inline-eval arm, and
/// a protected gate/config operand asks.
///
/// `source` is the string `rest` was whitespace-split from. The program text
/// is read off it — the exact argument the shell hands the interpreter, with
/// its newlines and runs of blanks ([`faithful_tail`]; backlog 2026-11-13: the
/// space re-join let a `#` comment swallow the system-harm call on the next
/// line, and the program was Allowed). When the text cannot be read off a
/// source and a word spans several tokens, the program that was judged is not
/// the one that runs, so an Allow becomes an Ask ([`word_separators_lost`]).
pub(in crate::detect) fn analyze_code_interpreter(
    cmd: &str,
    rest: &[&str],
    source: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let verdict = judge_invocation(cmd, rest, source, depth, ctx);
    if matches!(verdict, Decision::Allow) && word_separators_lost(source, rest, 0) {
        let mut facts = InterpreterFacts::new(class::LINE_BREAKS_LOST);
        facts.call = cmd.to_string();
        return super::judge::judge(&facts);
    }
    verdict
}

/// Whether a shell expansion in the words AFTER a Python `-c` program is
/// `argv` data that cannot become code, so the "that program contains a shell
/// expansion" template Ask must not fire on it (backlog d6de38be:
/// `python3 -c "import sys;print(open(sys.argv[1]).read())" "$HOME/x"` was
/// asked about `$HOME/x`, a word Python never reads as program text).
///
/// Python ends its option list at `-c`: the next word is the program and every
/// later word is `sys.argv[1:]`. But the candidate set judged by
/// [`interpreter_code_verdict`] also holds those words (a program may run
/// them), so the exemption is granted only when ALL of these are observed:
///   * the interpreter is Python;
///   * the program word is determined ([`inline_eval_program_word`]);
///   * the program itself carries no `$` and no backtick — an expansion IN the
///     program keeps the Ask (user ruling 2026-11-12);
///   * the program, read with the Python tokenizer, never hands a string to a
///     shell, a process or dynamic execution
///     ([`python_file::python_strings_never_reach_a_shell`] plus the two
///     marker scans), so an operand it receives cannot be run.
///
/// Anything else — including an undetermined program word — answers `false`
/// and leaves the template check exactly as before. What the exemption does
/// NOT cover: a command substitution in an operand runs in the SHELL and is
/// judged by the shell analyser, not here; a program that writes or removes an
/// `argv` path it cannot resolve is still asked by the path-mutation check.
fn python_argv_expansions_are_data(
    cmd: &str,
    rest: &[&str],
    pos: usize,
    inline: &str,
    source: Option<&str>,
) -> bool {
    if strip_version_suffix(cmd) != "python" {
        return false;
    }
    let Some(program) = inline_eval_program_word(rest, pos, inline, source) else {
        return false;
    };
    let program = python_file::python_newlines(&program);
    !program.contains('$')
        && !program.contains('`')
        && !runs_shell_strings(&program)
        && !has_dynamic_code_execution(&program)
        && python_file::python_strings_never_reach_a_shell(&program)
}

/// A perl program that is exactly ONE single-quoted shell word (nothing for the
/// shell to expand), holds no `$`, and that the perl lexer
/// ([`perl_runs_unjudged_code`]) reads to its end with no exec or backtick in
/// CODE. A backtick left over is text (a heredoc body, a comment), not a
/// template the shell will substitute. Anything else answers `false`.
fn perl_single_quoted_program_is_data(
    cmd: &str,
    rest: &[&str],
    pos: usize,
    inline: &str,
    source: Option<&str>,
    payloads: &[String],
) -> bool {
    if strip_version_suffix(cmd) != "perl" {
        return false;
    }
    let Some((_, true)) = inline_eval_program_shape(rest, pos, inline, source) else {
        return false;
    };
    let Some(program) = inline_eval_program_word(rest, pos, inline, source) else {
        return false;
    };
    // The first payload must be this very program (it is what gets lexed);
    // the later payloads are re-splits of the same tail.
    !program.contains('$')
        && payloads.first() == Some(&program)
        && !perl_runs_unjudged_code(std::slice::from_ref(&program))
}

/// Backlog 1f6e5e90. An ALLOWLIST judgment: true only when every inline Perl
/// program is positively recognised as nothing but `s`/`tr`/`y` operators
/// ([`perl_substitution_only`]) and none of the old marker lists fires.
/// Anything else (a call, `CORE::`, `readpipe`, an `e` flag, an unparsable
/// shape) is NOT inert. Only an inert program may have its target-less `>`
/// skipped in the program-text shell pass. Empty `payloads` is NOT inert.
///
/// `payloads` holds the program word FIRST, then the other candidate readings
/// of the same tail ([`interpreter_payloads_after`]); only the first must be a
/// substitution-only program, every one must clear the marker lists, and no
/// later word may carry another eval flag (a second `-e` program would be one
/// of those candidates and is not parsed here, so it makes the call not inert).
fn perl_program_is_inert(payloads: &[String], rest: &[&str], pos: usize) -> bool {
    let second_program = rest.iter().skip(pos + 1).any(|w| {
        w.starts_with('-') && !w.starts_with("--") && w[1..].chars().any(|c| c == 'e' || c == 'E')
            || w.starts_with("--")
    });
    !second_program
        && payloads.first().is_some_and(|p| perl_substitution_only(p))
        && payloads
            .iter()
            .all(|p| !runs_shell_strings(p) && !has_dynamic_code_execution(p))
}

/// Reads one delimited part starting at `cs[*i]` (the opener); a bracket
/// opener nests. Returns the body and leaves `*i` past the closer, or `None`
/// when unterminated.
fn perl_read_delimited(cs: &[char], i: &mut usize) -> Option<String> {
    let open = *cs.get(*i)?;
    let close = match open {
        '{' => '}',
        '(' => ')',
        '[' => ']',
        '<' => '>',
        c => c,
    };
    let nests = close != open;
    let mut depth = 1usize;
    let mut body = String::new();
    *i += 1;
    while let Some(&c) = cs.get(*i) {
        if c == '\\' {
            body.push(c);
            *i += 1;
            body.push(*cs.get(*i)?);
            *i += 1;
            continue;
        }
        if nests && c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                *i += 1;
                return Some(body);
            }
        }
        body.push(c);
        *i += 1;
    }
    None
}

/// True only for a program made of `s<d>..<d>..<d>flags`, `tr`/`y` forms
/// separated by `;` and whitespace, with no `e` flag and no code-bearing
/// interpolation (`(?{`, `(??{`, `@{`, `${`) in any part. Any other token makes
/// it false, so an unknown shape is never inert.
fn perl_substitution_only(program: &str) -> bool {
    let cs: Vec<char> = program.chars().collect();
    let mut i = 0usize;
    let mut statements = 0usize;
    loop {
        while cs.get(i).is_some_and(|c| c.is_whitespace() || *c == ';') {
            i += 1;
        }
        if i >= cs.len() {
            return statements > 0;
        }
        let (is_subst, skip) = if cs[i] == 's' {
            (true, 1)
        } else if cs[i] == 'y' {
            (false, 1)
        } else if cs[i] == 't' && cs.get(i + 1) == Some(&'r') {
            (false, 2)
        } else {
            return false;
        };
        i += skip;
        let Some(&d) = cs.get(i) else { return false };
        if d.is_alphanumeric() || d == '_' || d.is_whitespace() || d == ';' || d == '=' || d == ','
        {
            return false;
        }
        let bracket = matches!(d, '{' | '(' | '[' | '<');
        let Some(first) = perl_read_delimited(&cs, &mut i) else {
            return false;
        };
        let second_ok = if bracket {
            while cs.get(i).is_some_and(|c| c.is_whitespace()) {
                i += 1;
            }
            // The replacement of a bracketed form opens with its own delimiter.
            match cs.get(i) {
                Some(c) if !c.is_alphanumeric() && *c != '_' && *c != ';' => {}
                _ => return false,
            }
            perl_read_delimited(&cs, &mut i)
        } else {
            i -= 1;
            perl_read_delimited(&cs, &mut i)
        };
        let Some(second) = second_ok else {
            return false;
        };
        let flags_start = i;
        while cs.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
        }
        let flags: String = cs[flags_start..i].iter().collect();
        let allowed = if is_subst { "gimsxnpuadlr" } else { "cdsr" };
        if !flags.chars().all(|f| allowed.contains(f)) {
            return false;
        }
        if !perl_part_is_literal(&first, is_subst) || !perl_part_is_literal(&second, false) {
            return false;
        }
        statements += 1;
    }
}

/// A literal-only part of an `s`/`tr`/`y` operator. Perl evaluates code inside
/// a part through any sigil (`$x`, `@h{EXPR}`, `$h[EXPR]`, `${ … }`, `@{[ … ]}`)
/// and through `(?{ … })`, so NO unescaped `$` or `@` is allowed, except a `$`
/// that is the very last character of a pattern (the end anchor). A backslash
/// escapes the next character (`\$`, `\@`, `\\` are literals); a trailing lone
/// backslash is not a complete escape and is rejected.
fn perl_part_is_literal(part: &str, trailing_dollar_ok: bool) -> bool {
    let cs: Vec<char> = part.chars().collect();
    let mut i = 0usize;
    while i < cs.len() {
        match cs[i] {
            '\\' => {
                if i + 1 >= cs.len() {
                    return false;
                }
                i += 2;
                continue;
            }
            '$' if trailing_dollar_ok && i + 1 == cs.len() => {}
            '$' | '@' => return false,
            '(' if part[char_byte_offset(&cs, i)..].starts_with("(?{")
                || part[char_byte_offset(&cs, i)..].starts_with("(??{") =>
            {
                return false
            }
            _ => {}
        }
        i += 1;
    }
    true
}

/// Perl's `q(…)` / `qq{…}` / `q[…]` quote-like operators spell a string
/// literal that the quote scanners ([`quoted_string_literals`]) do not see, so a
/// path or command written that way was never judged (backlog 1f6e5e90:
/// `truncate(q(/etc/hosts),0)` reached Allow). Returns a copy of `program` with
/// each such operator rewritten as a double-quoted literal, or `None` when no
/// operator was found or a body cannot be rewritten (contains `"`). It is an
/// ADDED reading: the caller judges it next to the original text, never instead.
fn perl_quote_like_as_quoted(program: &str) -> Option<String> {
    let cs: Vec<char> = program.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    let mut changed = false;
    while i < cs.len() {
        let c = cs[i];
        let prev_ok = i == 0
            || !(cs[i - 1].is_alphanumeric()
                || matches!(cs[i - 1], '_' | '$' | '@' | '%' | '>' | '&'));
        if c == 'q' && prev_ok {
            let mut j = i + 1;
            if cs.get(j) == Some(&'q') {
                j += 1;
            }
            if let Some(&d) = cs.get(j) {
                if matches!(d, '(' | '{' | '[' | '<' | '/' | '|' | '!') {
                    let mut k = j;
                    if let Some(body) = perl_read_delimited(&cs, &mut k) {
                        if !body.contains('"') {
                            out.push('"');
                            out.push_str(&body);
                            out.push('"');
                            i = k;
                            changed = true;
                            continue;
                        }
                    }
                }
            }
        }
        out.push(c);
        i += 1;
    }
    changed.then_some(out)
}

/// Does any inline Perl program spell code execution this module cannot
/// evaluate: `qx`, `readpipe`, `system`, `exec`, `eval`, `require`, `do EXPR`,
/// a pipe-open string, or a backtick? A pure `s`/`tr` rewrite
/// ([`perl_substitution_only`]) is skipped; for the rest see
/// [`perl_exec_tokens`]. A program that cannot be lexed to its end counts as a
/// hit (Deny), never as clean.
fn perl_runs_unjudged_code(payloads: &[String]) -> bool {
    payloads.iter().enumerate().any(|(n, p)| {
        if perl_substitution_only(p) {
            return false;
        }
        // Candidate readings after the program word are the operand words
        // (`m.json`); a bare file name is not a program.
        if n > 0
            && (p.contains('.') || p.contains('/'))
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-' | '+'))
        {
            return false;
        }
        perl_exec_tokens(p)
    })
}

/// Lexical scan of one Perl program (see [`perl_runs_unjudged_code`]). Quoted
/// strings, `q`/`qq`/`qw`, `m`/`qr` and `s`/`tr`/`y` operators and bare `/re/`
/// literals are read with their real delimiters (backslash escapes honoured), so
/// a keyword inside one is data and a quote character inside a regex cannot
/// hide later code. Anything that cannot be read to its end, an `e`-flagged
/// substitution, a code-bearing interpolation (`@{`, `${`, backtick, `(?{`), a
/// two-argument/`-|` pipe string next to an `open`, and the keywords `qx`,
/// `readpipe`, `system` (also `&system`), `exec`, `eval`, `require`, `fork`,
/// `syscall` and `do EXPR` (a `do BLOCK` is plain code, scanned as such) are
/// unjudged. An unparsable shape is unjudged, never Allow.
fn perl_exec_tokens(program: &str) -> bool {
    // True for a detection AND for a program that cannot be read to the end.
    let mut unread = false;
    perl_exec_scan(program, &mut unread, 0, None)
}

/// Decode the numeric escapes of a double-quoted Perl string (`\x7c`,
/// `\x{7c}`, `\174`, `\N{U+7C}`) so a `|` spelled that way is seen; other
/// escapes are kept as written.
fn perl_decode_escapes(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < cs.len() {
        if cs[i] != '\\' || i + 1 >= cs.len() {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let n = cs[i + 1];
        let (digits, radix, next) = if n == 'x' {
            if cs.get(i + 2) == Some(&'{') {
                let end = cs[i + 2..].iter().position(|&c| c == '}');
                match end {
                    Some(e) => (
                        cs[i + 3..i + 2 + e].iter().collect::<String>(),
                        16,
                        i + 3 + e,
                    ),
                    None => (String::new(), 16, i + 2),
                }
            } else {
                let d: String = cs[i + 2..]
                    .iter()
                    .take(2)
                    .take_while(|c| c.is_ascii_hexdigit())
                    .collect();
                let l = d.len();
                (d, 16, i + 2 + l)
            }
        } else if n == 'N' && cs.get(i + 2) == Some(&'{') && cs.get(i + 3) == Some(&'U') {
            let end = cs[i + 2..].iter().position(|&c| c == '}');
            match end {
                Some(e) => (
                    cs[i + 3..i + 2 + e]
                        .iter()
                        .collect::<String>()
                        .trim_start_matches("U+")
                        .to_string(),
                    16,
                    i + 3 + e,
                ),
                None => (String::new(), 16, i + 2),
            }
        } else if n.is_digit(8) {
            let d: String = cs[i + 1..]
                .iter()
                .take(3)
                .take_while(|c| c.is_digit(8))
                .collect();
            let l = d.len();
            (d, 8, i + 1 + l)
        } else {
            out.push('\\');
            out.push(n);
            i += 2;
            continue;
        };
        match u32::from_str_radix(&digits, radix)
            .ok()
            .and_then(char::from_u32)
        {
            Some(ch) => {
                out.push(ch);
                i = next;
            }
            None => {
                // Undecodable numeric escape: keep it visible and make the
                // string look piped so the caller errs to Deny.
                out.push('|');
                i = next.max(i + 2);
            }
        }
    }
    out
}

/// After the word `open` (ending at `from`): does THIS call pipe, or can it not
/// be told? True when the MODE argument (the second one) is not a single plain
/// string literal (a variable, a `chr(..)` call or a concatenation can spell a
/// pipe open that no literal scan sees), or when the literal, after decoding
/// numeric escapes, starts or ends with `|`. A literal mode like `"<"` is false.
fn perl_open_pipes(cs: &[char], from: usize) -> bool {
    let mut j = from;
    while cs.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    if cs.get(j) == Some(&'(') {
        j += 1;
    }
    let mut depth = 0i32;
    loop {
        let Some(&c) = cs.get(j) else { return false };
        match c {
            '\'' | '"' => {
                if perl_read_delimited(cs, &mut j).is_none() {
                    return true;
                }
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            ';' => return false,
            ',' if depth == 0 => {
                j += 1;
                break;
            }
            '=' if depth == 0 && cs.get(j + 1) == Some(&'>') => {
                j += 2;
                break;
            }
            _ => {}
        }
        j += 1;
    }
    while cs.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    // The mode must be ONE plain literal, followed by `,` / `)` / `;` / end; its
    // decoded body decides whether this call pipes.
    let (interpolating, mut k) = match cs.get(j) {
        Some('\'') => (false, j),
        Some('"') => (true, j),
        Some('q') => {
            let mut k = j + 1;
            let qq = cs.get(k) == Some(&'q');
            if qq {
                k += 1;
            }
            match cs.get(k) {
                Some(d) if !d.is_alphanumeric() && *d != '_' && !d.is_whitespace() => (qq, k),
                _ => return true,
            }
        }
        _ => return true,
    };
    let Some(body) = perl_read_delimited(cs, &mut k) else {
        return true;
    };
    let dec = if interpolating {
        perl_decode_escapes(&body)
    } else {
        body
    };
    let t = dec.trim();
    if t.starts_with('|') || t.ends_with('|') {
        return true;
    }
    while cs.get(k).is_some_and(|c| c.is_whitespace()) {
        k += 1;
    }
    !matches!(cs.get(k), None | Some(',' | ')' | ';'))
}

/// Does the program prefix `prefix` (everything before some position) end in
/// CODE context, i.e. is the position not inside a string, a quote-like
/// operator, a heredoc or a comment? Decided by lexing the prefix forward with
/// [`perl_exec_scan`], twice:
///   1. the prefix alone must scan clean (no hit, nothing unterminated): a quote
///      or heredoc still open at its end makes the scan report `unread`, and
///      any hit means the scan stopped early so the context is unknown;
///   2. the prefix plus a probe `'` must be UNREAD: in code the probe opens a
///      string that never closes, whereas inside a comment it is swallowed
///      (clean) and inside a `'` string it would close it (clean).
/// Every other outcome, and a recursion depth at the cap, is `false` ("not
/// code"), so the caller reads `<<` as a shift (fail closed).
fn perl_position_is_code(prefix: &[char], depth: usize) -> bool {
    // Each level rescans the prefix twice and may probe again for every
    // `} <<` inside it, so the cap is low; past it the answer is "not code".
    if depth >= 3 {
        return false;
    }
    let text: String = prefix.iter().collect();
    let mut unread = false;
    if perl_exec_scan(&text, &mut unread, depth + 1, None) || unread {
        return false;
    }
    let probed = format!("{text} '");
    let mut probe_unread = false;
    let hit = perl_exec_scan(&probed, &mut probe_unread, depth + 1, None);
    hit && probe_unread
}

/// `cs[..i]` ends (past whitespace) with `}`: is its matching `{` directly
/// preceded by `print` / `printf` / `say` / `exec` / `system`? Unmatched or
/// anything else is false (the caller then reads `<<` as a shift: code stays scanned).
fn perl_brace_block_after_print_word(cs: &[char], i: usize, scan_depth: usize) -> bool {
    let mut k = i;
    while k > 0 && cs[k - 1].is_whitespace() {
        k -= 1;
    }
    if k == 0 || cs[k - 1] != '}' {
        return false;
    }
    let mut depth = 0i32;
    let mut j = k;
    while j > 0 {
        j -= 1;
        match cs[j] {
            '}' => depth += 1,
            '{' => {
                depth -= 1;
                if depth == 0 {
                    // A filehandle block is a plain expression. A quote, `#`,
                    // backtick or newline inside it means this naive brace
                    // match may have paired a brace that sits in a string or
                    // comment: not provably a filehandle block (shift reading).
                    if cs[j + 1..k - 1]
                        .iter()
                        .any(|c| matches!(c, '"' | '\'' | '`' | '#' | '\n'))
                    {
                        return false;
                    }
                    let mut e = j;
                    while e > 0 && cs[e - 1].is_whitespace() {
                        e -= 1;
                    }
                    let mut s = e;
                    while s > 0 && (cs[s - 1].is_alphanumeric() || cs[s - 1] == '_') {
                        s -= 1;
                    }
                    if s > 0 && matches!(cs[s - 1], '$' | '@' | '%' | '>' | ':') {
                        return false;
                    }
                    // Is this `{` in CODE? Lex the program from its start up to
                    // the `{` with the real scanner (strings, quote-like
                    // operators, comments, heredocs): see
                    // `perl_position_is_code`. Undeterminable is "not a block".
                    if !perl_position_is_code(&cs[..j], scan_depth) {
                        return false;
                    }
                    let w: String = cs[s..e].iter().collect();
                    return matches!(w.as_str(), "print" | "printf" | "say" | "exec" | "system");
                }
            }
            _ => {}
        }
    }
    false
}

/// Can an interpolating heredoc body run code? `@{` / `${` blocks, a subscript
/// on an interpolated variable (`@a[...]`, `@h{...}`, `$x[...]`, `$x->{...}`,
/// whose index is an expression), or a regex code block (`(?{` / `(??{`: the
/// heredoc may be a pattern under `use re 'eval'`). A bare backtick is text.
fn perl_heredoc_body_may_run_code(body: &str) -> bool {
    if body.contains("(?{") || body.contains("(??{") {
        return true;
    }
    let cs: Vec<char> = body.chars().collect();
    for (k, &c) in cs.iter().enumerate() {
        if c != '@' && c != '$' {
            continue;
        }
        let mut j = k + 1;
        while cs
            .get(j)
            .is_some_and(|x| x.is_alphanumeric() || matches!(x, '_' | ':' | '$'))
        {
            j += 1;
        }
        if cs.get(j..j + 2) == Some(&['-', '>'][..]) {
            j += 2;
        }
        if matches!(cs.get(j), Some('[' | '{')) {
            return true;
        }
    }
    false
}

/// At `cs[i..]` (just after a package-name word): a package separator (`::`
/// or the old `'`) followed by `name`.
fn perl_pkg_sep_then(cs: &[char], i: usize, name: &str) -> bool {
    let k = if cs.get(i..i + 2) == Some(&[':', ':'][..]) {
        i + 2
    } else if cs.get(i) == Some(&'\'') {
        i + 1
    } else {
        return false;
    };
    name.chars()
        .enumerate()
        .all(|(n, ch)| cs.get(k + n) == Some(&ch))
}

fn perl_has_code_interpolation(s: &str) -> bool {
    s.contains("@{")
        || s.contains("${")
        || s.contains('`')
        || s.contains("(?{")
        || s.contains("(??{")
}

fn perl_exec_scan(program: &str, unread: &mut bool, depth: usize, init: Option<char>) -> bool {
    let mut cs: Vec<char> = program.chars().collect();
    let mut i = 0usize;
    // Last non-space char / word before `i`, to tell a regex `/` from division.
    let mut last_sig: Option<char> = init;
    let mut last_word = String::new();
    while i < cs.len() {
        let c = cs[i];
        let prev_word =
            i > 0 && (cs[i - 1].is_alphanumeric() || matches!(cs[i - 1], '_' | '$' | '@'));
        if c == '`' {
            return true;
        }
        if c == '\\' {
            i += 2;
            last_sig = Some('x');
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // A `#` comment runs to the end of the line (`$#x` is a variable).
        if c == '#' && (i == 0 || cs[i - 1] != '$') {
            while i < cs.len() && cs[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // A here-document: the body starts on the line after the one holding the
        // `<<TAG` token and is data (`<<'T'`), an interpolating string (`<<T`,
        // `<<"T"`) or a shell command (`` <<`T` ``, a hit). The body is cut out
        // of the text so the rest of the line is still scanned as code.
        // After a VALUE (a number, a variable, `)`, `]`, `}`, a string or regex
        // literal) `<<` is a left shift, not a heredoc: reading it as a heredoc
        // would cut the following lines out of the scan and hide code. Only a
        // bareword (`print`, `push`, a bareword function) or an operator
        // precedes a real heredoc, so after a value the lines stay code.
        let after_value = c == '<'
            && match last_sig {
                None => false,
                // `print {$fh} <<E`: a `{...}` block right after a print-like word
                // is a filehandle block, so `<<` after it opens a heredoc.
                Some('}') => !perl_brace_block_after_print_word(&cs, i, depth),
                Some(p) if matches!(p, ')' | ']' | '"') => true,
                Some(p) if p.is_alphanumeric() || p == '_' => last_word.is_empty(),
                Some(_) => false,
            };
        if c == '<' && cs.get(i + 1) == Some(&'<') && !after_value {
            let mut j = i + 2;
            let indent = cs.get(j) == Some(&'~');
            if indent {
                j += 1;
            }
            let head: Option<(Option<char>, String, usize)> = match cs.get(j) {
                Some(&q) if matches!(q, '"' | '\'' | '`') => {
                    match cs[j + 1..].iter().position(|&x| x == q) {
                        Some(e) => {
                            Some((Some(q), cs[j + 1..j + 1 + e].iter().collect(), j + e + 2))
                        }
                        None => {
                            *unread = true;
                            return true;
                        }
                    }
                }
                Some(&t) if t.is_alphabetic() || t == '_' => {
                    let mut e = j;
                    while e < cs.len() && (cs[e].is_alphanumeric() || cs[e] == '_') {
                        e += 1;
                    }
                    Some((None, cs[j..e].iter().collect(), e))
                }
                _ => None,
            };
            if let Some((quote, tag, after)) = head {
                if quote == Some('`') {
                    return true;
                }
                let Some(nl) = cs[after..].iter().position(|&x| x == '\n') else {
                    *unread = true;
                    return true;
                };
                let body_start = after + nl + 1;
                let mut pos = body_start;
                let mut found: Option<(usize, usize)> = None;
                while pos <= cs.len() {
                    let line_end = cs[pos..]
                        .iter()
                        .position(|&x| x == '\n')
                        .map_or(cs.len(), |e| pos + e);
                    let line: String = cs[pos..line_end].iter().collect();
                    let line = line.trim_end_matches('\r');
                    let line = if indent { line.trim_start() } else { line };
                    if line == tag {
                        found = Some((pos, (line_end + 1).min(cs.len())));
                        break;
                    }
                    if line_end >= cs.len() {
                        break;
                    }
                    pos = line_end + 1;
                }
                let Some((term_start, term_end)) = found else {
                    *unread = true;
                    return true;
                };
                let body: String = cs[body_start..term_start].iter().collect();
                cs.drain(body_start..term_end);
                // A backtick or `(?{` in an interpolating heredoc body is plain
                // text; only `@{` / `${` interpolate code there.
                if quote != Some('\'')
                    && perl_heredoc_body_may_run_code(&body)
                    && perl_exec_scan(&body, unread, depth + 1, None)
                {
                    return true;
                }
                i = after;
                last_sig = Some('"');
                last_word.clear();
                continue;
            }
        }
        // `"` opens a string even right after a letter (`print"x"`); only `$"`
        // (the list-separator variable) is not one.
        if (c == '"' && (i == 0 || cs[i - 1] != '$')) || (c == '\'' && !prev_word) {
            let Some(body) = perl_read_delimited(&cs, &mut i) else {
                *unread = true;
                return true;
            };
            if c == '"'
                && perl_has_code_interpolation(&body)
                && perl_exec_scan(&body, unread, depth + 1, None)
            {
                return true;
            }
            last_sig = Some('"');
            last_word.clear();
            continue;
        }
        if c == '/' {
            let regex_here = match last_sig {
                None => true,
                Some(p)
                    if matches!(p, '~' | '(' | ',' | ';' | '{' | '!' | '=' | '&' | '|' | '?') =>
                {
                    true
                }
                Some(_) => matches!(
                    last_word.as_str(),
                    "if" | "unless"
                        | "and"
                        | "or"
                        | "not"
                        | "split"
                        | "grep"
                        | "while"
                        | "until"
                        | "return"
                        | "x"
                ),
            };
            let regex_here = regex_here
                || matches!(last_sig, Some('.' | '<' | ':' | '+' | '*' | '%' | '^'))
                || matches!(
                    last_word.as_str(),
                    "print"
                        | "say"
                        | "push"
                        | "unshift"
                        | "join"
                        | "map"
                        | "lt"
                        | "gt"
                        | "le"
                        | "ge"
                        | "eq"
                        | "ne"
                        | "cmp"
                );
            // After a value (`)`, `]`, `}`, a variable, a number, a bareword) a
            // `/` is division OR a regex and only the program's grammar says
            // which: judge BOTH readings. A `/` that opens no terminated regex is
            // division.
            if !regex_here {
                let mut k = i;
                if perl_read_delimited(&cs, &mut k).is_none() {
                    last_sig = Some('/');
                    last_word.clear();
                    i += 1;
                    continue;
                }
                if depth >= 6 {
                    return true;
                }
                // Judge the program under each reading that can be read to the
                // end: a detection under ANY readable reading is a hit; clean
                // only if some reading was read through and none detected;
                // unreadable under every reading is a hit too (unread).
                let rest_div: String = cs[i + 1..].iter().collect();
                let mut u_div = false;
                let r_div = perl_exec_scan(&rest_div, &mut u_div, depth + 1, Some('/'));
                let mut after = k;
                while cs.get(after).is_some_and(|f| f.is_ascii_alphabetic()) {
                    after += 1;
                }
                let body_text: String = cs[i + 1..k.saturating_sub(1).max(i + 1)].iter().collect();
                let rest_re: String = cs[after..].iter().collect();
                let mut u_re = false;
                let r_re = if perl_has_code_interpolation(&body_text) {
                    true
                } else {
                    perl_exec_scan(&rest_re, &mut u_re, depth + 1, Some('"'))
                };
                let detect = (r_div && !u_div) || (r_re && !u_re);
                if detect {
                    return true;
                }
                if u_div && u_re {
                    *unread = true;
                    return true;
                }
                return false;
            }
            if regex_here {
                let Some(body) = perl_read_delimited(&cs, &mut i) else {
                    *unread = true;
                    return true;
                };
                if perl_has_code_interpolation(&body) {
                    return true;
                }
                while cs.get(i).is_some_and(|f| f.is_ascii_alphabetic()) {
                    i += 1;
                }
                last_sig = Some('"');
                last_word.clear();
                continue;
            }
        }
        if c.is_alphabetic() && !prev_word {
            let start = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            let word: String = cs[start..i].iter().collect();
            let mut nj = i;
            while cs.get(nj).is_some_and(|c| c.is_whitespace()) {
                nj += 1;
            }
            let next = cs.get(nj).copied();
            // `system => 1`: a hash key, not a call.
            let fat_comma = next == Some('=') && cs.get(nj + 1) == Some(&'>');
            if !fat_comma {
                match word.as_str() {
                    "qx" | "readpipe" | "system" | "exec" | "fork" | "syscall" | "open2"
                    | "open3" | "Open2" | "Open3" => return true,
                    // `eval BLOCK` is plain code, scanned as such; `eval EXPR` is not.
                    "eval" if next != Some('{') => return true,
                    // `require VERSION` loads nothing; `require FILE` runs it.
                    "require" => {
                        let version = next.is_some_and(|n| n.is_ascii_digit())
                            || (next == Some('v')
                                && cs.get(nj + 1).is_some_and(|n| n.is_ascii_digit()));
                        if !version {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            if word == "open" && perl_open_pipes(&cs, i) {
                return true;
            }
            if word == "use"
                && cs.get(nj..nj + 3) == Some(&['l', 'i', 'b'][..])
                && !cs
                    .get(nj + 3)
                    .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                // `use lib` rewrites @INC so unjudged files load (policy ruling).
                return true;
            }
            // `IPC::Cmd` / `IPC'Cmd` (the old `'` package separator) and
            // `Module::Load` / `Module'Load` run code from a string or path.
            if (word == "IPC" && perl_pkg_sep_then(&cs, i, "Cmd"))
                || (word == "Module" && perl_pkg_sep_then(&cs, i, "Load"))
            {
                return true;
            }
            // A `format NAME =` body is picture text up to a lone `.` line, not
            // code: a quote in it opens nothing. Its argument lines (the line
            // after a picture line holding `@` / `^`) ARE Perl and are scanned.
            // Only at statement start: `F->format =` is a method call.
            if word == "format" && !fat_comma && matches!(last_sig, None | Some(';' | '{' | '}')) {
                let mut j = nj;
                while cs
                    .get(j)
                    .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
                {
                    j += 1;
                }
                while cs.get(j).is_some_and(|c| matches!(c, ' ' | '\t')) {
                    j += 1;
                }
                if cs.get(j) == Some(&'=') && cs.get(j + 1) != Some(&'>') {
                    let mut e = j + 1;
                    while cs.get(e).is_some_and(|c| matches!(c, ' ' | '\t' | '\r')) {
                        e += 1;
                    }
                    if cs.get(e) == Some(&'\n') {
                        let mut pos = e + 1;
                        let mut args = String::new();
                        let mut expect_args = false;
                        let mut brace = 0i32;
                        let mut all_args = false;
                        let mut end = None;
                        while pos <= cs.len() {
                            let line_end = cs[pos..]
                                .iter()
                                .position(|&x| x == '\n')
                                .map_or(cs.len(), |k| pos + k);
                            let raw: String = cs[pos..line_end].iter().collect();
                            let line = raw.trim_end_matches('\r');
                            if line == "." {
                                // An argument block whose `{` never closed is
                                // unreadable: leave `end` unset (Deny).
                                if brace <= 0 {
                                    end = Some((line_end + 1).min(cs.len()));
                                }
                                break;
                            }
                            if expect_args || all_args {
                                args.push_str(line);
                                args.push('\n');
                                // A `{` argument list may span lines. A brace
                                // inside a string or comment makes the count
                                // unreliable, so once an argument line opens a
                                // `{` EVERY remaining line up to the `.` is
                                // scanned as code (never as picture text).
                                if line.contains('{') {
                                    all_args = true;
                                }
                                brace += line.matches('{').count() as i32;
                                brace -= line.matches('}').count() as i32;
                                expect_args = brace > 0;
                                if !expect_args {
                                    brace = 0;
                                }
                            } else if !line.starts_with('#') {
                                expect_args = line.contains('@') || line.contains('^');
                            }
                            if line_end >= cs.len() {
                                break;
                            }
                            pos = line_end + 1;
                        }
                        let Some(end) = end else {
                            *unread = true;
                            return true;
                        };
                        if depth >= 6 {
                            return true;
                        }
                        let mut u = false;
                        if perl_exec_scan(&args, &mut u, depth + 1, None) || u {
                            return true;
                        }
                        i = end;
                        last_sig = Some(';');
                        last_word.clear();
                        continue;
                    }
                }
            }
            if word == "do" {
                let mut j = i;
                while cs.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if cs.get(j) != Some(&'{') {
                    return true;
                }
            }
            if matches!(
                word.as_str(),
                "q" | "qq" | "qw" | "qr" | "m" | "s" | "tr" | "y"
            ) && last_sig != Some('-')
            {
                let mut j = i;
                while cs.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                let spaced = j > i;
                if let Some(&d) = cs.get(j) {
                    let is_key = d == '=' || d == ',' || d == ';' || d == ')' || d == '}';
                    // `y,a,b,` / `m,x,` / `s;a;b;` / `q=x=`: `,` `;` `=` are valid
                    // delimiters but also what a bareword `y` / `q` before a
                    // comma, `;` or `=` looks like. Judge the delimited reading
                    // too: a hit under it is a hit (the plain-word reading below
                    // would read a following `'` as a string and hide code).
                    if is_key
                        && matches!(d, ',' | ';' | '=')
                        && !(d == '=' && cs.get(j + 1) == Some(&'>'))
                    {
                        if depth >= 6 {
                            return true;
                        }
                        let mut k = j;
                        if let Some(first) = perl_read_delimited(&cs, &mut k) {
                            let mut second = Some(String::new());
                            if matches!(word.as_str(), "s" | "tr" | "y") {
                                k -= 1;
                                second = perl_read_delimited(&cs, &mut k);
                            }
                            if let Some(second) = second {
                                let fs = k;
                                while cs.get(k).is_some_and(|f| f.is_ascii_alphabetic()) {
                                    k += 1;
                                }
                                let flags: String = cs[fs..k].iter().collect();
                                if (flags.contains('e') && word != "tr" && word != "y")
                                    || perl_has_code_interpolation(&first)
                                    || perl_has_code_interpolation(&second)
                                {
                                    return true;
                                }
                                let rest: String = cs[k..].iter().collect();
                                let mut u = false;
                                if perl_exec_scan(&rest, &mut u, depth + 1, Some('"')) && !u {
                                    return true;
                                }
                            }
                        }
                    }
                    let delim_ok = !d.is_alphanumeric()
                        && d != '_'
                        && !is_key
                        && (!spaced || matches!(d, '(' | '{' | '[' | '<' | '/'));
                    if delim_ok {
                        i = j;
                        let bracket = matches!(d, '{' | '(' | '[' | '<');
                        let Some(first) = perl_read_delimited(&cs, &mut i) else {
                            return true;
                        };
                        let mut second = String::new();
                        if matches!(word.as_str(), "s" | "tr" | "y") {
                            if bracket {
                                while cs.get(i).is_some_and(|c| c.is_whitespace()) {
                                    i += 1;
                                }
                                match cs.get(i) {
                                    Some(c) if !c.is_alphanumeric() && *c != '_' && *c != ';' => {}
                                    _ => return true,
                                }
                            } else {
                                i -= 1;
                            }
                            let Some(s2) = perl_read_delimited(&cs, &mut i) else {
                                return true;
                            };
                            second = s2;
                        }
                        let fs = i;
                        while cs.get(i).is_some_and(|f| f.is_ascii_alphabetic()) {
                            i += 1;
                        }
                        let flags: String = cs[fs..i].iter().collect();
                        if flags.contains('e') && word != "tr" && word != "y" {
                            return true;
                        }
                        if perl_has_code_interpolation(&first)
                            || perl_has_code_interpolation(&second)
                        {
                            return true;
                        }
                        last_sig = Some('"');
                        last_word.clear();
                        continue;
                    }
                }
            }
            last_sig = Some('a');
            last_word = word;
            continue;
        }
        last_sig = Some(c);
        last_word.clear();
        i += 1;
    }
    false
}

fn char_byte_offset(cs: &[char], i: usize) -> usize {
    cs[..i].iter().map(|c| c.len_utf8()).sum()
}

/// [`analyze_code_interpreter`] before its undetermined-text check.
fn judge_invocation(
    cmd: &str,
    rest: &[&str],
    source: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    if strip_version_suffix(cmd) == "osascript" {
        if let Some(deny) = osascript_app_delete(rest) {
            return deny;
        }
    }
    if let Some(pos) = interpreter_inline_eval_pos(cmd, rest) {
        let mut payloads = interpreter_payloads_after(rest, pos, source);
        // Glued forms, where the program is in the SAME token as the flag:
        // short `-c<payload>` and long `--eval=<payload>`.
        let flag = rest[pos];
        let mut inline = "";
        if let Some((_, value)) = flag.split_once('=') {
            inline = value;
            payloads.extend(inline_command_payloads(rest, pos, value, source));
        } else if is_short_flag(flag) {
            let letters = interpreter_eval_flag_letters(cmd);
            if let Some(idx) = flag[1..].find(|c: char| letters.contains(c)) {
                inline = &flag[1 + idx + 1..];
                payloads.extend(inline_command_payloads(rest, pos, inline, source));
            }
        }
        if strip_version_suffix(cmd) == "perl" {
            let added: Vec<String> = payloads
                .iter()
                .filter_map(|p| perl_quote_like_as_quoted(p))
                .collect();
            payloads.extend(added);
        }
        let perl_readpipe = strip_version_suffix(cmd) == "perl"
            && payloads
                .iter()
                .any(|p| p.to_ascii_lowercase().contains("readpipe"));
        let verdict = interpreter_code_verdict(
            &Shape::new(
                format!("`{cmd}` is invoked with an inline-eval flag"),
                ProgramFeed::NotStdin,
            ),
            &payloads,
            depth,
            ctx,
            !(python_argv_expansions_are_data(cmd, rest, pos, inline, source)
                || perl_single_quoted_program_is_data(cmd, rest, pos, inline, source, &payloads)),
            if strip_version_suffix(cmd) == "python" {
                PythonReader::InlineEval
            } else if strip_version_suffix(cmd) == "perl"
                && perl_program_is_inert(&payloads, rest, pos)
            {
                PythonReader::PerlInert
            } else {
                PythonReader::NotPython
            },
            false,
        );
        if verdict.is_deny() {
            return verdict;
        }
        // A Python program that does not tokenise (an unterminated string or
        // triple quote, an unbalanced bracket) has no known string/code
        // boundary, so nothing in it can be shown to be data: Ask, never Allow
        // (#1626). Judged on the program word only — the words after it are
        // `sys.argv`, not code.
        if strip_version_suffix(cmd) == "python"
            && payloads
                .first()
                .is_some_and(|p| !python_file::python_program_tokenises(p))
        {
            let mut facts = InterpreterFacts::new(class::PYTHON_UNTOKENISABLE);
            facts.shape = format!("`{cmd}` is invoked with an inline-eval flag");
            return super::judge::judge(&facts);
        }
        if !matches!(verdict, Decision::Allow) {
            return verdict;
        }
        if perl_readpipe {
            let mut facts = InterpreterFacts::new(class::PERL_READPIPE_UNJUDGED);
            facts.call = cmd.to_string();
            return super::judge::judge(&facts);
        }
        // Any other Perl spelling that runs code or a shell string blastguard
        // does not evaluate (`qx`, `system`, `exec`, `eval`, `do`, backticks):
        // undetermined, so Deny. A path-shaped word in the program that is a
        // system path makes it system harm instead (the shell string may write
        // it, e.g. `system sprintf(q(echo hi %s /etc/hosts), chr 62)`).
        // A positively inert program (nothing but `s`/`tr` rewrites, no marker,
        // no second `-e`) runs nothing; its other candidate readings are operand
        // words (`m.json`), not code.
        if strip_version_suffix(cmd) == "perl"
            && !perl_program_is_inert(&payloads, rest, pos)
            && perl_runs_unjudged_code(&payloads)
        {
            for p in &payloads {
                for word in p.split(|c: char| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '(' | ')' | '{' | '}' | '[' | ']' | '"' | '\'' | ',' | ';'
                        )
                }) {
                    if word.starts_with('/') || word.starts_with('~') {
                        if let Some(d) =
                            super::super::system_path_block("perl shell string", word, ctx)
                        {
                            if d.is_deny() {
                                return d;
                            }
                        }
                    }
                }
            }
            let mut facts = InterpreterFacts::new(class::PERL_EXEC_UNJUDGED);
            facts.call = cmd.to_string();
            return super::judge::judge(&facts);
        }
        // An interpreter is also an EDITOR. `perl -i -pe 's/x//' .githooks/pre-commit`
        // has a harmless program and a gate file for an operand, and until the
        // arm above started allowing benign programs, its blanket Ask was the
        // only thing stopping it.
        // The word after a separate `-e` is the PROGRAM, not a file operand: a
        // `{*STDOUT}` or `*` inside it is Perl text, not a glob over a path.
        // `rest` is the whitespace-split source, so a quoted program spans
        // several tokens (`'print`, `{*STDOUT}`, `E'`). Dropped only when the
        // tokens from `pos + 1` on, with blanks and quote characters removed,
        // add up EXACTLY to the program payload so normalised; otherwise every
        // word stays an operand.
        let norm = |s: &str| -> String {
            s.chars()
                .filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '"'))
                .collect()
        };
        let mut drop_len = 0usize;
        if strip_version_suffix(cmd) == "perl" && inline.is_empty() {
            if let Some(target) = payloads.first().map(|p| norm(p)) {
                let mut acc = String::new();
                for k in 1..=rest.len().saturating_sub(pos + 1) {
                    acc.push_str(&norm(rest[pos + k]));
                    if !target.is_empty() && acc == target {
                        drop_len = k;
                        break;
                    }
                    if acc.len() >= target.len() {
                        break;
                    }
                }
            }
        }
        let operand_words: Vec<&str> = rest
            .iter()
            .enumerate()
            .filter(|(n, _)| !(*n > pos && *n <= pos + drop_len))
            .map(|(_, w)| *w)
            .collect();
        if let Some(ask) =
            protected_operand_ask(cmd, &operand_words, interpreter_edits_in_place(cmd, rest))
        {
            return ask;
        }
        return Decision::Allow;
    }

    // The operand text is read off `source` so the here-string and the
    // process-substitution payload keep their newlines. Whitespace-joining
    // the tokens is NOT lossless: it collapsed `python3 <<< "import os # x
    // os.chmod(…)"` into one commented-out line and Allowed it (backlog
    // 2026-11-13). Without a source the re-join remains, and
    // `analyze_code_interpreter` refuses to Allow when that loses separators.
    let text = faithful_tail(source, rest, 0).map_or_else(|| rest.join(" "), str::to_string);
    let stdin_operand = interpreter_stdin_operand(rest);
    let opens_heredoc = opens_here_document(&text);
    let mut payloads: Vec<String> = here_string_operands(&text)
        .into_iter()
        .map(|(payload, _)| payload)
        .collect();
    // A PROCESS SUBSTITUTION IS A COMMAND, NOT A PROGRAM. `python3 <(cat
    // evil.py)` hands the interpreter a `/dev/fd/…` file whose contents are the
    // OUTPUT of `cat evil.py` — so the substitution's own text says as little
    // about the program as the upstream stage of `cat evil.py | python3` does,
    // which is nothing. Pushing it verbatim made `payloads` non-empty and so
    // walked straight past the empty-set guard below; measured 2026-09-09,
    // `python3 <(cat evil.py)` and `node <(cat evil.js)` reached Allow while
    // their pipe twins asked, and the Deny on the destructive spellings was
    // incidental — it came from analysing the inner `echo`'s literal, not from
    // any reading of the program.
    //
    // Taking the inner command's string LITERALS is the same rule the pipe arm
    // in `analyze_interpreter_stdin_exec` already uses: `<(echo "console.log(1)")`
    // is readable and benign, `<(cat evil.py)` yields nothing and falls to the
    // empty-set Ask. The two mirrors now answer alike.
    let subs = process_substitution_payloads(&text);
    let has_process_substitution = !subs.is_empty();
    for sub in &subs {
        payloads.extend(quoted_string_literals(sub));
    }
    if opens_heredoc {
        // The here-document body is whatever follows the `<<TAG` token; hand
        // the whole operand text to the auditor rather than trying to find the
        // terminator, since a missed terminator must not silence the audit.
        payloads.push(text.clone());
    }

    // An in-place editor is an EDITOR whatever supplies its program. The
    // inline-eval arm above is not the only way to hand `perl -i` / `ruby -i`
    // a program: `perl -i.bak -p t.pl .githooks/pre-commit` reads it from a
    // script FILE and rewrites the protected operand exactly as
    // `perl -i -pe …` does. Before CA-blastguard-01 (2026W39) this shape fell
    // straight through to the script-file `Allow` below with no protected-path
    // check at all, so the gate file was rewritten without ever being asked.
    // Only in-place invocations are judged here: they are the ones whose
    // trailing tokens are file operands with certainty (see
    // [`interpreter_edits_in_place`]).
    let in_place_ask = if interpreter_edits_in_place(cmd, rest) {
        protected_operand_ask(cmd, rest, true)
    } else {
        None
    };

    if stdin_operand.is_none() && !opens_heredoc && !has_process_substitution && payloads.is_empty()
    {
        // A script file, a module, or a bare REPL. Nothing on this command line
        // is a program to audit — but an in-place edit of a protected operand
        // is still a gate-disabling write and asks.
        return in_place_ask.unwrap_or(Decision::Allow);
    }

    let shape = match stdin_operand {
        Some(op) => Shape::new(
            format!("`{cmd} {op}` reads its program from stdin"),
            ProgramFeed::Stdin,
        ),
        None if opens_heredoc => Shape::new(
            format!("`{cmd}` is fed a here-document"),
            ProgramFeed::NotStdin,
        ),
        None => Shape::new(
            format!("`{cmd}` is fed a substituted source"),
            ProgramFeed::NotStdin,
        ),
    };
    let verdict = interpreter_code_verdict(
        &shape,
        &payloads,
        depth,
        ctx,
        !here_document_delimiter_is_quoted(&text),
        if strip_version_suffix(cmd) == "python" {
            PythonReader::Stdin
        } else {
            PythonReader::NotPython
        },
        false,
    );
    if matches!(verdict, Decision::Allow) {
        if let Some(ask) = in_place_ask {
            return ask;
        }
    }
    verdict
}

#[cfg(test)]
mod perl_inert_tests {
    use super::perl_substitution_only;

    #[test]
    fn blocked_repro_programs_are_substitution_only() {
        assert!(perl_substitution_only(
            r"s/judge: &dyn Fn\(&str\) -> Decision\)/judge: &Probes<'_>)/g; s/judge: &dyn Fn\(&str\) -> Decision,/judge: &Probes<'_>,/g; s/let verdict = judge\(&format!/let verdict = (judge.judge)(&format!/"
        ));
        assert!(perl_substitution_only(
            r"s/pub\(crate\) fn raise\(legacy: Decision, command: &str, judge: &Probes<.\_>\) -> Decision \{/pub(crate) fn raise(legacy: Decision, command: &str, judge: &Probes<'_>) -> Decision {/"
        ));
    }

    #[test]
    fn code_bearing_shapes_are_not_inert() {
        assert!(!perl_substitution_only(
            "s{x}{CORE::readpipe(q(echo hi >))}e"
        ));
        assert!(!perl_substitution_only("s/x/y/e"));
        assert!(!perl_substitution_only("s/x/@{[ system q(id) ]}/"));
        assert!(!perl_substitution_only(
            "s{a}{@h{truncate(q(/etc/hosts),0)}}"
        ));
        assert!(!perl_substitution_only("s/a/$h{x}/"));
        assert!(!perl_substitution_only("s/a/$x->[0]/"));
        assert!(perl_substitution_only(r"s/a$/b\$c\@d/"));
        assert!(!perl_substitution_only("print 1"));
        assert!(!perl_substitution_only(""));
    }
}
