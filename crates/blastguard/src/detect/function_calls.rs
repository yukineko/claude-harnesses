//! The CALL-TIME reading of shell functions defined on the command line
//! (backlog bdce0261).
//!
//! bash does not expand a function body when the function is DEFINED; it
//! expands it each time the function is CALLED, with the variables in effect
//! at that moment. The rest of the analyser reads the line in text order, so
//! a body was judged — if at all — with the variables of its DEFINITION:
//!
//! ```text
//! L=<safe>; f() { echo x > $L; }; L=/etc/hosts; f    # writes /etc/hosts
//! f() { rm -f $L; }; L=/etc/hosts; f                 # deletes /etc/hosts
//! ```
//!
//! were both Allow, while the same write or delete written out in place is
//! refused. [`function_call_reading`] spells the line the way it runs: each
//! definition is replaced by the no-op `:` (defining a function runs nothing)
//! and each call is replaced by its body in a brace group, at the call site.
//! The caller judges that text IN ADDITION to the original, the most
//! restrictive verdict winning, so this reading can only add a verdict, never
//! remove one (the definition-time reading still stands).
//!
//! Modelled: `NAME() {`, `NAME () {`, `function NAME {`, `function NAME() {`,
//! and the `{` on the following line; bodies spanning one or many lines;
//! nested brace groups and nested definitions inside a body; a call as the
//! command word of a segment, after compound keywords (`if`, `then`, `!`, `{`,
//! …), assignment prefixes and opening `(`; calls inside a body (inlined with
//! the definitions in effect at the CALL, bounded by [`MAX_INLINE_DEPTH`]).
//!
//! Undetermined (the caller resolves it to Ask, never to clean): a CALL to a
//! function whose definition shape is not modelled (`f() ( … )`, a redirect on
//! the definition, a body that never closes), recursion deeper than
//! [`MAX_INLINE_DEPTH`], an inlined text larger than [`MAX_INLINED_LEN`], and
//! a segment layout this module cannot place back onto the text.
//!
//! A call inside a command substitution (`x=$(f)`, `` x=`f` ``, `"$(f)"`,
//! `<(f)`, nested `$(echo $(f))`; backlog 671f3dfa) is read too: bash runs
//! the substitution body in a subshell, at the segment, BEFORE the command it
//! stands in, with the variables and functions in effect there. So each
//! executed substitution body of a segment whose inlining changes it is
//! spelt, inlined, as a subshell `( … )` placed just before the segment's
//! command (after its compound keywords and opening `(`), the substitution
//! itself left in place. Functions defined inside the body stay inside its
//! subshell (they do not reach the definitions of the rest of the line). A
//! body that opens with `(` (`$((…))` arithmetic, which runs no command) is
//! not read this way.
//!
//! A call through a wrapper word (`command`, `builtin`, `exec`, `env`, `nohup`,
//! [`CALL_WRAPPER_WORDS`], with the options after it skipped) IS read as a call
//! of the wrapped word: restrictive, because blastguard cannot show which shell
//! reads the line (bash's `command f` skips function lookup).
//!
//! NOT modelled (the call is not recognised, so this reading adds nothing for
//! it — the original reading still applies): a call through `eval` /
//! `xargs`, inside an unterminated substitution, and a function body read from
//! a here-document fed to a shell.

use std::collections::HashMap;

use super::compound::{split_first_word, strip_unmatched_close_parens, COMPOUND_PREFIX_WORDS};
use super::heredoc::here_document_layout;
use super::segment::{split_segments_with_separators, SeparatedSegment};
use super::shell_lex::ShellLexed;
use super::substitution::executed_substitution_payloads;
use super::vars::{defined_function_names, dequoted_command_head};
use super::words::is_assignment;

/// How many calls deep one inlining may go (a call inside an inlined body
/// inside an inlined body …). A recursive function reaches it and is
/// Undetermined.
const MAX_INLINE_DEPTH: usize = 8;

/// The largest inlined text this reading builds; beyond it the reading is
/// Undetermined rather than truncated.
const MAX_INLINED_LEN: usize = 256 * 1024;

/// A function definition as read off the line.
#[derive(Clone)]
enum Def {
    /// A `{ … }` body: its raw text between the braces.
    Brace(String),
    /// A definition whose body or extent this module does not model.
    Unmodelled,
}

/// The line with every call of a function defined on it replaced by that
/// function's body, judged at the call site. See the module docs.
///
/// [`ShellLexed::Same`] when the line defines no function (or no rewrite
/// changes it); [`ShellLexed::Undetermined`] when a call cannot be inlined.
pub(super) fn function_call_reading(cmd: &str) -> ShellLexed {
    // Cheap gate: every modelled definition shape holds `(` or `function`.
    if !(cmd.contains('(') || cmd.contains("function")) {
        return ShellLexed::Same;
    }
    if has_unmodelled_call(cmd) {
        return ShellLexed::Undetermined;
    }
    let mut defs: HashMap<String, Def> = HashMap::new();
    match inline_calls(cmd, &mut defs, 0) {
        Err(()) => ShellLexed::Undetermined,
        Ok((text, true)) if text != cmd => ShellLexed::Text(text),
        Ok(_) => ShellLexed::Same,
    }
}

/// The functions defined on the line with their `{ ... }` body text. Empty when the line
/// defines none or a definition cannot be read (the callers then fall back to their other
/// readings; this is only an extra reading).
pub(super) fn function_bodies(cmd: &str) -> Vec<(String, String)> {
    if !(cmd.contains('(') || cmd.contains("function")) {
        return Vec::new();
    }
    let mut defs: HashMap<String, Def> = HashMap::new();
    if inline_calls(cmd, &mut defs, 0).is_err() {
        return Vec::new();
    }
    defs.into_iter()
        .filter_map(|(n, d)| match d {
            Def::Brace(b) => Some((n, b)),
            Def::Unmodelled => None,
        })
        .collect()
}

/// True when a command word calls a function defined on the line in a way
/// this module does not inline: the name is spelt with a quote or a
/// backslash (`\g`, `'g'`), is `:`, or was defined together with other names
/// (zsh `x echo () { … }`). The call then runs a body nobody read, so the
/// reading is undetermined (fail closed), as for every other unmodelled call.
fn has_unmodelled_call(cmd: &str) -> bool {
    let segs = split_segments_with_separators(cmd);
    let (is_body, _) = here_document_layout(&segs);
    let mut plain: Vec<String> = Vec::new();
    let mut odd: Vec<String> = Vec::new();
    for (i, seg) in segs.iter().enumerate() {
        if is_body.get(i).copied().unwrap_or(false) {
            continue;
        }
        let names = defined_function_names(&seg.text);
        let multi = names.len() > 1;
        for n in names {
            if multi || n == ":" {
                odd.push(n);
            } else {
                plain.push(n);
            }
        }
    }
    if plain.is_empty() && odd.is_empty() {
        return false;
    }
    segs.iter().enumerate().any(|(i, seg)| {
        if is_body.get(i).copied().unwrap_or(false) {
            return false;
        }
        dequoted_command_head(&seg.text)
            .is_some_and(|(raw, dq)| odd.contains(&dq) || (raw != dq && plain.contains(&dq)))
    })
}

/// Byte ranges of `segs` in `text`. Every segment text is a substring of
/// `text`, in order (the splitter copies characters, it never rewrites them);
/// `Err` when that does not hold, so the caller cannot rewrite a wrong range.
fn locate(text: &str, segs: &[SeparatedSegment]) -> Result<Vec<(usize, usize)>, ()> {
    let mut out = Vec::with_capacity(segs.len());
    let mut cursor = 0usize;
    for seg in segs {
        if seg.text.is_empty() {
            out.push((cursor, cursor));
            continue;
        }
        let pos = text.get(cursor..).ok_or(())?.find(&seg.text).ok_or(())?;
        let start = cursor + pos;
        let end = start + seg.text.len();
        out.push((start, end));
        cursor = end;
    }
    Ok(out)
}

/// A character bash accepts in a function name for the shapes modelled here.
/// `:` is deliberately absent (the fork bomb `:(){ … }` has its own rule).
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'
}

/// What a segment that OPENS a function definition says.
enum Head {
    /// `{` follows on the same segment; the body starts at this byte offset
    /// within the segment text.
    Brace { name: String, body_off: usize },
    /// The header ends the segment; the `{` must open the next segment.
    BraceNext { name: String },
    /// A header followed by a body shape this module does not model.
    Unmodelled { name: String },
}

/// Read a function-definition header at the start of `seg`, or `None` when the
/// segment does not open a definition.
fn def_head(seg: &str) -> Option<Head> {
    let lead = seg.len() - seg.trim_start().len();
    let t = &seg[lead..];
    let (name, after, keyword) = if let Some(rest) = t.strip_prefix("function") {
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            return None;
        }
        let r = rest.trim_start();
        let n: String = r.chars().take_while(|c| name_char(*c)).collect();
        if n.is_empty() {
            return None;
        }
        let after = &r[n.len()..];
        (n, after, true)
    } else {
        let n: String = t.chars().take_while(|c| name_char(*c)).collect();
        if n.is_empty() {
            return None;
        }
        (n.clone(), &t[n.len()..], false)
    };
    // `()`, optional after `function NAME`, required otherwise.
    let after_ws = after.trim_start();
    let rest = if let Some(r) = after_ws.strip_prefix('(') {
        r.trim_start().strip_prefix(')')?
    } else if keyword && (after.is_empty() || after.starts_with(|c: char| c.is_whitespace())) {
        after
    } else {
        return None;
    };
    let rest_trim = rest.trim_start();
    if rest_trim.is_empty() {
        return Some(Head::BraceNext { name });
    }
    if let Some(r) = rest_trim.strip_prefix('{') {
        if r.is_empty() || r.starts_with(|c: char| c.is_whitespace()) {
            let body_off = seg.len() - r.len();
            return Some(Head::Brace { name, body_off });
        }
    }
    Some(Head::Unmodelled { name })
}

/// The `{` that opens a segment (after leading whitespace), as the byte offset
/// just past it, or `None`.
fn leading_open_brace(seg: &str) -> Option<usize> {
    let lead = seg.len() - seg.trim_start().len();
    let r = seg[lead..].strip_prefix('{')?;
    (r.is_empty() || r.starts_with(|c: char| c.is_whitespace())).then(|| seg.len() - r.len())
}

/// The `}` that opens a segment: `Some(rest after it)`.
fn leading_close_brace(seg: &str) -> Option<&str> {
    let r = seg.trim_start().strip_prefix('}')?;
    (r.is_empty() || r.starts_with(|c: char| c.is_whitespace() || c == ')')).then_some(r)
}

/// How many brace groups a body piece opens: leading `{` words (after compound
/// keywords) and nested `NAME() {` headers.
fn opens(piece: &str) -> usize {
    if let Some(Head::Brace { .. }) = def_head(piece) {
        return 1;
    }
    let mut n = 0;
    let mut rest = piece;
    while let Some((w, tail)) = split_first_word(rest) {
        if w == "{" {
            n += 1;
        } else if !COMPOUND_PREFIX_WORDS.contains(&w) || w == "}" {
            break;
        }
        rest = tail;
    }
    n
}

/// The one function name `eval` is given as its whole argument text
/// (`eval f`, `eval "f"`, `eval 'f'`), which it then runs as a call of `f`.
fn eval_called_name(args: &str) -> Option<&str> {
    let t = args.trim().trim_end_matches(')');
    let t = t
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
        .unwrap_or(t);
    (!t.is_empty() && t.chars().all(name_char)).then_some(t)
}

/// Wrapper words that run the word after them. A real shell may or may not
/// run a function through them (`command f` skips function lookup in bash),
/// but blastguard cannot show which shell reads the line, so the wrapped word
/// is read as a CALL (restrictive: it can only add a verdict). Options
/// (`-p`, `-i`) after such a wrapper are skipped.
const CALL_WRAPPER_WORDS: &[&str] = &["command", "builtin", "exec", "env", "nohup"];

/// The command word of a segment, as `(byte offset within seg, word)`, after
/// compound keywords, assignment prefixes, call wrappers and opening `(`.
fn call_word(seg: &str) -> Option<(usize, &str)> {
    let mut off = 0usize;
    let mut wrapped = false;
    loop {
        let rest = &seg[off..];
        let lead = rest.len() - rest.trim_start().len();
        off += lead;
        let rest = &seg[off..];
        if let Some(r) = rest.strip_prefix('(') {
            if !r.starts_with('(') {
                off += 1;
                continue;
            }
        }
        let (w, _) = split_first_word(rest)?;
        if (COMPOUND_PREFIX_WORDS.contains(&w) && w != "}") || is_assignment(w) {
            off += w.len();
            continue;
        }
        if CALL_WRAPPER_WORDS.contains(&w) || (wrapped && w.starts_with('-')) {
            wrapped = true;
            off += w.len();
            continue;
        }
        let w = w.trim_end_matches(')');
        return (!w.is_empty()).then_some((off, w));
    }
}

/// The byte offset within `seg` where its command starts: after compound
/// keywords and opening `(`, before any assignment prefix (an assignment
/// prefix may itself hold the substitution).
fn command_start(seg: &str) -> usize {
    let mut off = 0usize;
    loop {
        let rest = &seg[off..];
        off += rest.len() - rest.trim_start().len();
        let rest = &seg[off..];
        if let Some(r) = rest.strip_prefix('(') {
            if !r.starts_with('(') {
                off += 1;
                continue;
            }
        }
        match split_first_word(rest) {
            Some((w, _)) if COMPOUND_PREFIX_WORDS.contains(&w) && w != "}" => off += w.len(),
            _ => return off,
        }
    }
}

/// The executed command-substitution bodies of `seg` that inlining changes,
/// each inlined (with a copy of `defs`: a function defined in the body stays
/// in its subshell) and spelt as a subshell `( … )` followed by `; `, in
/// source order. Empty when no body calls a function defined on the line.
fn hoisted_substitutions(
    seg: &str,
    defs: &HashMap<String, Def>,
    depth: usize,
) -> Result<String, ()> {
    let mut out = String::new();
    for payload in executed_substitution_payloads(seg) {
        // `$((…))` arithmetic: its body is an expression, not a command.
        if payload.starts_with('(') {
            continue;
        }
        let mut inner_defs = defs.clone();
        let (inner, changed) = inline_calls(&payload, &mut inner_defs, depth + 1)?;
        if !changed {
            continue;
        }
        out.push_str("( ");
        out.push_str(inner.trim());
        out.push_str("\n); ");
        if out.len() > MAX_INLINED_LEN {
            return Err(());
        }
    }
    Ok(out)
}

/// Rewrite `text`: definitions become `:`, calls become their body at the
/// call site, and an executed substitution body that calls a function is
/// spelt, inlined, as a subshell before its segment's command. Returns the text and whether anything changed.
fn inline_calls(
    text: &str,
    defs: &mut HashMap<String, Def>,
    depth: usize,
) -> Result<(String, bool), ()> {
    if depth > MAX_INLINE_DEPTH {
        return Err(());
    }
    let segs = split_segments_with_separators(text);
    let offs = locate(text, &segs)?;
    let (is_body, _) = here_document_layout(&segs);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut changed = false;
    let mut i = 0usize;
    while i < segs.len() {
        if is_body.get(i).copied().unwrap_or(false) {
            i += 1;
            continue;
        }
        let (start, end) = offs[i];
        if let Some(head) = def_head(&segs[i].text) {
            let (name, def, last) = read_definition(text, &segs, &offs, &is_body, i, head);
            out.push_str(&text[cursor..start]);
            out.push(':');
            cursor = offs[last].1;
            defs.insert(name, def);
            changed = true;
            i = last + 1;
            continue;
        }
        // Backlog 671f3dfa: a call inside `$(…)` / backticks runs too, before
        // the segment's command, with the same variables and functions.
        let hoist = hoisted_substitutions(&segs[i].text, defs, depth)?;
        if !hoist.is_empty() {
            let at = start + command_start(&segs[i].text);
            out.push_str(&text[cursor..at]);
            out.push_str(&hoist);
            cursor = at;
            changed = true;
        }
        if let Some((woff, word)) = call_word(&segs[i].text) {
            // 687ece3c: `eval f` runs the function `f` as `f` does.
            let target = if word == "eval" {
                eval_called_name(&segs[i].text[woff + word.len()..]).unwrap_or(word)
            } else {
                word
            };
            if let Some(def) = defs.get(target).cloned() {
                let Def::Brace(body) = def else {
                    return Err(());
                };
                let (inner, _) = inline_calls(&body, defs, depth + 1)?;
                let ws = start + woff;
                let (_, closes, _) = strip_unmatched_close_parens(&text[ws..end]);
                let mut b = inner.trim();
                if let Some(s) = b.strip_suffix(';') {
                    if !s.ends_with(';') {
                        b = s.trim_end();
                    }
                }
                let b = if b.is_empty() { ":" } else { b };
                out.push_str(&text[cursor..ws]);
                drop_call_wrappers(&mut out);
                out.push_str("{ ");
                out.push_str(b);
                out.push_str("\n}");
                // The call's here-document / here-string feeds the body's commands.
                out.push_str(&here_redirects(&text[ws + word.len()..end]));
                out.push_str(&")".repeat(closes));
                cursor = end;
                changed = true;
            }
        }
        if out.len() > MAX_INLINED_LEN {
            return Err(());
        }
        i += 1;
    }
    out.push_str(&text[cursor..]);
    if out.len() > MAX_INLINED_LEN {
        return Err(());
    }
    Ok((out, changed))
}

/// Read the definition opened at segment `i`: its name, its body (or
/// [`Def::Unmodelled`]), and the index of its last segment.
fn read_definition(
    text: &str,
    segs: &[SeparatedSegment],
    offs: &[(usize, usize)],
    is_body: &[bool],
    i: usize,
    head: Head,
) -> (String, Def, usize) {
    let (name, body_start, first_piece_idx) = match head {
        Head::Unmodelled { name } => return (name, Def::Unmodelled, i),
        Head::Brace { name, body_off } => {
            let start = offs[i].0 + body_off;
            (name, start, i)
        }
        Head::BraceNext { name } => {
            let Some(next) = segs.get(i + 1) else {
                return (name, Def::Unmodelled, i);
            };
            match leading_open_brace(&next.text) {
                Some(off) => (name, offs[i + 1].0 + off, i + 1),
                None => return (name, Def::Unmodelled, i),
            }
        }
    };
    let mut depth = 1usize;
    // The first piece is the text after the opening `{` in its segment.
    let first_piece = &text[body_start..offs[first_piece_idx].1];
    depth += opens(first_piece);
    for k in first_piece_idx + 1..segs.len() {
        if is_body.get(k).copied().unwrap_or(false) {
            continue;
        }
        let piece = &segs[k].text;
        if let Some(after) = leading_close_brace(piece) {
            depth -= 1;
            if depth == 0 {
                let after = after.trim();
                if !(after.is_empty() || after.starts_with('#')) {
                    // A redirect (or anything else) on the definition itself.
                    return (name, Def::Unmodelled, k);
                }
                let body = text[body_start..offs[k].0].to_string();
                return (name, Def::Brace(body), k);
            }
            continue;
        }
        depth += opens(piece);
    }
    // The body never closes: bash rejects the line, but the extent is unknown.
    (name, Def::Unmodelled, segs.len().saturating_sub(1))
}

/// The here-document / here-string redirections written in `rest` (the words after a call), as
/// ` <<'EOF'` / ` <<< word` text: the call's stdin is what the inlined body reads, so the
/// redirection must survive the call being replaced by its body. A quote opens a word that runs
/// to its closing quote; anything that is not a here redirection is dropped.
fn here_redirects(rest: &str) -> String {
    let b: Vec<char> = rest.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    let mut quote: Option<char> = None;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
            i += 1;
            continue;
        }
        if c == '<' && b.get(i + 1) == Some(&'<') {
            let mut j = i + 2;
            let mut op = String::from("<<");
            if matches!(b.get(j), Some('<') | Some('-')) {
                op.push(b[j]);
                j += 1;
            }
            while b.get(j) == Some(&' ') {
                j += 1;
            }
            let start = j;
            let mut q: Option<char> = None;
            while let Some(&ch) = b.get(j) {
                match q {
                    Some(qq) if ch == qq => q = None,
                    Some(_) => {}
                    None if ch == '\'' || ch == '"' => q = Some(ch),
                    None if ch.is_whitespace()
                        || matches!(ch, ';' | '|' | '&' | ')' | '<' | '>') =>
                    {
                        break
                    }
                    None => {}
                }
                j += 1;
            }
            let word: String = b[start..j].iter().collect();
            if !word.is_empty() {
                out.push(' ');
                out.push_str(&op);
                out.push(' ');
                out.push_str(&word);
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// Removes the wrapper words (`command`, `builtin`, `env -i`, ...) that end `out`: the call is
/// replaced by its body, and `command { ... }` is not a command line (the text would not parse,
/// so nothing could be read from it).
fn drop_call_wrappers(out: &mut String) {
    let mut keep = out.len();
    let mut end = out.len();
    loop {
        let t = &out[..end];
        let t = t.trim_end_matches([' ', '\t']);
        let start = t
            .rfind([' ', '\t', '\n', ';', '&', '|', '(', '{'])
            .map_or(0, |i| i + 1);
        let w = &t[start..];
        if CALL_WRAPPER_WORDS.contains(&w) {
            keep = start;
        } else if !(w.starts_with('-') && w.len() > 1) {
            break;
        }
        if start == 0 {
            break;
        }
        end = start;
    }
    out.truncate(keep);
}
