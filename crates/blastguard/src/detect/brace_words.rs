//! Brace expansion at the segment word layer (backlog 66e7a741, 46145358).
//!
//! The shell expands `{a,b}` BEFORE it execs anything, wherever the word
//! stands: `git reset {--hard,HEAD}` runs `git reset --hard HEAD` and
//! `{rm,-rf} /etc` runs `rm -rf /etc`. The detectors read the words as written,
//! so a flag or the command word hidden in a brace group was never seen
//! (`git reset {--hard,HEAD}` was Allow, `{rm,-rf} /etc` only an Ask). The
//! expansion therefore happens ONCE, here, and every detector is fed the word
//! list the shell passes — not per-detector patches.
//!
//! What is expanded: static comma groups, nested and repeated, in unquoted,
//! unescaped words ([`super::rm::expand_braces_in_word`], the same expander the
//! `rm` operand reader uses). What is left as written: assignment words
//! (`X={a,b}` is not brace-expanded by the shell), quoted text, words that
//! contain a substitution opener or closer (their bodies are analysed on their
//! own as payloads), any word that starts inside a quote opened by an earlier
//! word, literal `{x}` / `{}`, and sequence groups (`{a..c}`).
//! What cannot be established — an expansion past the bound — is
//! [`SegmentBraces::TooMany`], which the caller resolves to Ask.

use super::rm::{expand_braces_in_word, BraceWord};

/// Upper bound on the words one segment may brace-expand into in total.
const MAX_SEGMENT_EXPANSIONS: usize = 256;

pub(super) enum SegmentBraces {
    /// No word changes; judge the segment as written.
    Unchanged,
    /// The segment text with every expandable word replaced by its expansion.
    Expanded(String),
    /// The expansion exceeds the bound: what the shell runs is not established.
    TooMany,
}

/// Quote state carried across whitespace-separated tokens (a quoted string may
/// span several of them).
#[derive(Clone, Copy, PartialEq)]
enum Quote {
    None,
    Single,
    Double,
}

fn advance(mut q: Quote, tok: &str) -> Quote {
    let mut chars = tok.chars();
    while let Some(c) = chars.next() {
        q = match (q, c) {
            (Quote::Single, '\'') => Quote::None,
            (Quote::Single, _) => Quote::Single,
            (Quote::Double, '"') => Quote::None,
            (Quote::Double, '\\') => {
                chars.next();
                Quote::Double
            }
            (Quote::Double, _) => Quote::Double,
            (Quote::None, '\\') => {
                chars.next();
                Quote::None
            }
            (Quote::None, '\'') => Quote::Single,
            (Quote::None, '"') => Quote::Double,
            (Quote::None, _) => Quote::None,
        };
    }
    q
}

/// `NAME=...` / `NAME+=...`: an assignment word, which the shell does not
/// brace-expand.
fn is_assignment_word(tok: &str) -> bool {
    let Some(eq) = tok.find('=') else {
        return false;
    };
    let name = tok[..eq].strip_suffix('+').unwrap_or(&tok[..eq]);
    super::vars::is_shell_identifier(name)
}

pub(super) fn expand_segment(seg: &str) -> SegmentBraces {
    if !seg.contains('{') {
        return SegmentBraces::Unchanged;
    }
    let mut out = String::with_capacity(seg.len());
    let mut copied = 0usize;
    let mut changed = false;
    let mut total = 0usize;
    let mut quote = Quote::None;
    for tok in seg.split_whitespace() {
        let start = tok.as_ptr() as usize - seg.as_ptr() as usize;
        let at_top = quote == Quote::None;
        quote = advance(quote, tok);
        if !at_top || is_assignment_word(tok) || tok.contains(['(', ')', '`']) {
            continue;
        }
        match expand_braces_in_word(tok) {
            BraceWord::Unchanged => {}
            BraceWord::TooMany => return SegmentBraces::TooMany,
            BraceWord::Words(words) => {
                total += words.len();
                if total > MAX_SEGMENT_EXPANSIONS {
                    return SegmentBraces::TooMany;
                }
                out.push_str(&seg[copied..start]);
                out.push_str(&words.join(" "));
                copied = start + tok.len();
                changed = true;
            }
        }
    }
    if !changed {
        return SegmentBraces::Unchanged;
    }
    out.push_str(&seg[copied..]);
    SegmentBraces::Expanded(out)
}

/// The whole command line with every segment's braces expanded
/// ([`expand_segment`]) — the text the shell runs — or `None` when no segment
/// changes, a segment cannot be found back in the line, or an expansion is over
/// the bound (the caller keeps judging the line as written, which asks).
///
/// For the AST layers, which read one word per target: `cp src/lib.rs
/// sub/{a,b}.rs` is `cp src/lib.rs sub/a.rs sub/b.rs`, every word a literal
/// they can place (backlog badf720d).
pub(super) fn expand_line(line: &str) -> Option<String> {
    if !line.contains('{') {
        return None;
    }
    let mut out = String::with_capacity(line.len());
    let mut pos = 0;
    let mut changed = false;
    for seg in super::segment::split_segments(line) {
        let start = pos + line.get(pos..)?.find(seg.as_str())?;
        match expand_segment(&seg) {
            SegmentBraces::Unchanged => {}
            SegmentBraces::Expanded(e) => {
                out.push_str(line.get(pos..start)?);
                out.push_str(&e);
                pos = start + seg.len();
                changed = true;
            }
            SegmentBraces::TooMany => return None,
        }
    }
    if !changed {
        return None;
    }
    out.push_str(line.get(pos..)?);
    Some(out)
}

/// True when some word of `seg` has an unquoted brace expansion (`{a,b}`, `{1..3}`), read from
/// the parser (brush's `parse_brace_expansions` on each command word of the `detect::ast`
/// parse), never by a text pattern: a quoted `"{a,b}"`, `find -exec ... {} \;` and a `{ cmd; }`
/// group are not expansions. A segment the parser cannot read is `false` here (it keeps the
/// handling it had before the ruling).
pub(super) fn has_expansion(seg: &str) -> bool {
    use super::ast::{analyze, Analysis};
    let Analysis::Known(script) = analyze(seg) else {
        return false;
    };
    let options = brush_parser::ParserOptions::default();
    script.commands.iter().any(|c| {
        c.argv.iter().any(|w| {
            match std::panic::catch_unwind(|| {
                brush_parser::word::parse_brace_expansions(&w.raw, &options)
            }) {
                Ok(Ok(Some(pieces))) => pieces
                    .iter()
                    .any(|p| matches!(p, brush_parser::word::BraceExpressionOrText::Expr(_))),
                _ => false,
            }
        })
    })
}

/// The Deny for an unquoted brace expansion (rule `analysis-limit-brace-expansion`).
pub(super) fn expansion_deny() -> crate::model::Decision {
    super::analysis_call::judge_class(crate::facts::analysis_limit::class::BRACE_EXPANSION)
}

/// The Ask for a segment whose expansion exceeds the bound.
pub(super) fn too_many_ask() -> crate::model::Decision {
    super::analysis_call::judge_class(crate::facts::analysis_limit::class::BRACE_EXPANSION_TOO_MANY)
}

/// `seg` as the shell word list it expands to; `Err` when the expansion
/// exceeds the bound. For the line-level scans that read a segment's words
/// themselves (the high-blast tier), so they see what [`expand_segment`]'s
/// caller sees.
pub(super) fn expanded_text(seg: &str) -> Result<std::borrow::Cow<'_, str>, ()> {
    match expand_segment(seg) {
        SegmentBraces::Unchanged => Ok(std::borrow::Cow::Borrowed(seg)),
        SegmentBraces::Expanded(e) => Ok(std::borrow::Cow::Owned(e)),
        SegmentBraces::TooMany => Err(()),
    }
}

/// The most words one brace word may expand to at the entrance of the judgement.
const LINE_EXPANSION_MAX: usize = 64;

fn plain_brace_word(raw: &str) -> bool {
    raw.contains('{')
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./,-~{}".contains(c))
}

/// The words a plain comma list expands to (`/etc/{a,b}` is `/etc/a /etc/b`), for a word whose
/// text is only plain characters ([`plain_brace_word`]); `None` for any other word, a list that
/// does not expand fully, or one past [`LINE_EXPANSION_MAX`]. Read by the evaluator for a `for`
/// list, where the loop body is judged once per word.
pub(super) fn plain_expansion(raw: &str) -> Option<Vec<String>> {
    if !plain_brace_word(raw) {
        return None;
    }
    match expand_braces_in_word(raw) {
        BraceWord::Words(words)
            if words.len() <= LINE_EXPANSION_MAX
                && words
                    .iter()
                    .all(|x| !x.is_empty() && !x.contains(['{', '}'])) =>
        {
            Some(words)
        }
        _ => None,
    }
}

/// The line with every plain brace word of a command's arguments replaced, in the source text,
/// by the words the shell passes (`cp a/{b,c}/d /etc/x` becomes `cp a/b/d a/c/d /etc/x`), so
/// every rule judges the expanded line exactly as it would judge it written out. `None`: nothing
/// is replaced (the line does not parse, or holds no such word) and the line stays as written.
///
/// A word is replaced only when the parsed tree gives it as an unquoted ARGUMENT (never the
/// command word, never inside quotes, a comment, a heredoc body or `${...}`), its text is only
/// letters, digits and `_ . / , - ~ { }`, its braces are plain comma lists that expand fully
/// within [`LINE_EXPANSION_MAX`] words, and its recorded span is that very text in the line.
/// Everything else keeps the reading it had before.
pub fn expand_plain_words(cmd: &str) -> Option<String> {
    use super::ast;
    if !cmd.contains('{') {
        return None;
    }
    let ast::Analysis::Known(script) = ast::analyze_with_function_definitions(cmd) else {
        return None;
    };
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for c in &script.commands {
        for w in c.argv.iter().skip(1) {
            if w.quoting != ast::Quoting::Unquoted || !plain_brace_word(&w.raw) {
                continue;
            }
            if cmd.get(w.span.clone()) != Some(w.raw.as_str()) {
                continue;
            }
            let BraceWord::Words(words) = expand_braces_in_word(&w.raw) else {
                continue;
            };
            if words.len() > LINE_EXPANSION_MAX
                || words.iter().any(|x| x.is_empty() || x.contains(['{', '}']))
                // ruling 2026-12-11: a brace list that names an absolute path keeps the
                // restrictive reading of its pieces (`rm -rf {/tmp/a,/tmp/b}` is Deny)
                || words.iter().any(|x| x.starts_with(['/', '~']))
            {
                continue;
            }
            edits.push((w.span.clone(), words.join(" ")));
        }
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    edits.dedup_by(|a, b| a.0 == b.0);
    let mut out = cmd.to_string();
    let mut last_start = usize::MAX;
    for (r, text) in edits {
        if r.end > last_start {
            return None; // overlapping spans: the tree is not what this reads
        }
        out.replace_range(r.clone(), &text);
        last_start = r.start;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exp(s: &str) -> Option<String> {
        match expand_segment(s) {
            SegmentBraces::Expanded(e) => Some(e),
            _ => None,
        }
    }

    #[test]
    fn command_and_flag_words_expand() {
        assert_eq!(exp("{rm,-rf} /etc").as_deref(), Some("rm -rf /etc"));
        assert_eq!(
            exp("git reset {--hard,HEAD}").as_deref(),
            Some("git reset --hard HEAD")
        );
        assert_eq!(
            exp("git push {--force,origin} main").as_deref(),
            Some("git push --force origin main")
        );
    }

    #[test]
    fn product_order_is_bash_order() {
        assert_eq!(exp("echo {a,b}{c,d}").as_deref(), Some("echo ac ad bc bd"));
        assert_eq!(exp("echo x{1,2{y,z}}").as_deref(), Some("echo x1 x2y x2z"));
    }

    #[test]
    fn quoted_assignment_and_literal_braces_stay() {
        assert_eq!(exp("echo \"{a,b}\""), None);
        assert_eq!(exp("echo \"x {a,b} y\""), None);
        assert_eq!(exp("X={a,b} true"), None);
        assert_eq!(exp("echo {} {x} {1..3}"), None);
        assert_eq!(exp("echo $(echo {a,b})"), None);
    }

    #[test]
    fn over_bound_is_too_many() {
        let w = "{a,b}".repeat(9);
        assert!(matches!(
            expand_segment(&format!("echo {w}")),
            SegmentBraces::TooMany
        ));
    }
}
