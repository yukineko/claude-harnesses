//! Does a final answer leave a pending question / decision request for the
//! human? Structure first (A1): fenced code, blockquote lines, inline code and
//! 「」/『』 quotes are data, not the assistant's own question. What is left is
//! judged with the small vocabulary in `data/vocab.toml`.
//!
//! Result is a [`Determination`]: `Known(Some(evidence))` = pending,
//! `Known(None)` = no pending question, `Undetermined` = could not tell (the
//! caller blocks). Ambiguous structure (an unterminated fence or quote, which
//! would hide the rest of the text) is Undetermined, not "clean".

use harness_core::verdict::Determination;

use crate::vocab::Vocab;

/// Remove fenced code blocks and blockquote lines. `Err` on an unterminated fence.
pub(crate) fn strip_blocks(text: &str) -> Result<String, String> {
    let mut out: Vec<&str> = Vec::new();
    let mut in_fence: Option<char> = None;
    for line in text.lines() {
        let t = line.trim_start();
        let fence_char = if t.starts_with("```") {
            Some('`')
        } else if t.starts_with("~~~") {
            Some('~')
        } else {
            None
        };
        match (in_fence, fence_char) {
            (None, Some(c)) => in_fence = Some(c),
            (Some(open), Some(c)) if open == c => in_fence = None,
            (Some(_), _) => {}
            (None, None) => {
                if !t.starts_with('>') {
                    out.push(line);
                }
            }
        }
    }
    if in_fence.is_some() {
        return Err("unterminated fenced code block (the rest of the answer is unreadable)".into());
    }
    Ok(out.join("\n"))
}

/// Remove `inline code` spans. An odd number of backticks is left untouched
/// (more text stays visible = restrictive side).
fn strip_inline_code(text: &str) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    if parts.len() % 2 == 0 {
        return text.to_string();
    }
    parts
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, p)| *p)
        .collect()
}

/// Remove 「…」 / 『…』 spans (nesting counted). `Err` on an unclosed opener.
fn strip_quotes(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '「' | '『' => depth += 1,
            '」' | '』' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    if depth > 0 {
        return Err("unclosed 「」 quote (the rest of the answer is unreadable)".into());
    }
    Ok(out)
}

fn is_heading(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// Is this WHOLE fragment (surrounding brackets/colons/spaces trimmed) equal to
/// a none-marker from the vocabulary data, optionally preceded by a qualifier
/// from the data? Anything else is not "nothing to decide".
pub(crate) fn is_none_fragment(fragment: &str, v: &Vocab) -> bool {
    let t = fragment
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if t.is_empty() {
        return false;
    }
    let is_marker = |s: &str| v.none_markers.iter().any(|m| s == m.to_lowercase());
    is_marker(&t)
        || v.none_qualifiers.iter().any(|q| {
            t.strip_prefix(q.to_lowercase().as_str())
                .is_some_and(&is_marker)
        })
}

/// Byte offset of the earliest closing marker (vocab data) in `line`.
fn closing_start(line: &str, v: &Vocab) -> Option<usize> {
    v.closing_markers
        .iter()
        .filter_map(|m| line.find(m.as_str()))
        .min()
}

/// A real request inside a decision section whose first fragment said "none".
fn section_request(heading_tail: &str, body: &str, v: &Vocab) -> Option<String> {
    let has_marker = |s: &str| v.request_markers.iter().any(|m| s.contains(m.as_str()));
    if has_marker(heading_tail) || has_marker(body) {
        return Some(format!(
            "decision section still makes a request: {}",
            snippet(body)
        ));
    }
    body.lines()
        .find(|l| ends_with_question(l.trim(), v))
        .map(|l| format!("decision section asks a question: {}", snippet(l)))
}

fn ends_with_question(line: &str, v: &Vocab) -> bool {
    let t = line.trim_end_matches(|c: char| c.is_whitespace() || v.trailing_ignored.contains(c));
    v.question_marks.iter().any(|q| t.ends_with(q.as_str()))
}

pub(crate) fn snippet(s: &str) -> String {
    let s = s.trim();
    let cut: String = s.chars().take(80).collect();
    if s.chars().count() > 80 {
        format!("{cut}…")
    } else {
        cut
    }
}

/// The judgement. See module docs.
pub fn judge(answer: &str, v: &Vocab) -> Determination<Option<String>> {
    let cleaned = match strip_blocks(answer)
        .map(|s| strip_inline_code(&s))
        .and_then(|s| strip_quotes(&s))
    {
        Ok(s) => s,
        Err(why) => return Determination::undetermined(why),
    };
    let lines: Vec<&str> = cleaned.lines().collect();

    // Decision-request headings (vocabulary): the section body decides.
    for (i, line) in lines.iter().enumerate() {
        if !is_heading(line) {
            continue;
        }
        let lower = line.to_lowercase();
        let Some(term_end) = v
            .decision_heading_terms
            .iter()
            .filter_map(|t| {
                lower
                    .find(&t.to_lowercase())
                    .map(|p| p + t.to_lowercase().len())
            })
            .min()
        else {
            continue;
        };
        let body: String = lines[i + 1..]
            .iter()
            .take_while(|l| !is_heading(l))
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        // A none-fragment only ends the section when no real request follows
        // it: a request marker anywhere in the heading tail or body, or a body
        // line ending in a question mark, still asks the human.
        let request = section_request(&lower[term_end..], &body, v);
        // "## <term>（<none>）": the heading itself says nothing to decide.
        if is_none_fragment(&lower[term_end..], v) {
            if let Some(why) = request {
                return Determination::known(Some(why));
            }
            continue;
        }
        // The body's first clause (cut at a parenthesis or sentence break)
        // must EQUAL a none-marker (optionally after a qualifier from the vocab
        // data; see is_none_fragment) — a mere suffix match is not enough. An
        // empty body cannot tell: pending.
        let first_clause = body
            .lines()
            .next()
            .unwrap_or("")
            .split(['（', '(', '。'])
            .next()
            .unwrap_or("");
        if !is_none_fragment(first_clause, v) {
            return Determination::known(Some(format!(
                "decision-request heading: {}",
                snippet(line)
            )));
        }
        if let Some(why) = request {
            return Determination::known(Some(why));
        }
    }

    // Tail rule: a question mark ending the last prose line (looking back only
    // over list items, so a question followed by option bullets is still the
    // pending question) is a pending question. A question the same line goes
    // on to answer does not end with a question mark.
    for line in lines.iter().rev() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if ends_with_question(t, v) {
            return Determination::known(Some(format!(
                "question at the end of the answer: {}",
                snippet(t)
            )));
        }
        // A closing / default-continuation line does not answer the question
        // above it (or earlier on the same line): keep looking for it.
        if let Some(pos) = closing_start(t, v) {
            if ends_with_question(&t[..pos], v) {
                return Determination::known(Some(format!(
                    "question followed by a closing line: {}",
                    snippet(t)
                )));
            }
            continue;
        }
        if !is_list_item(t) {
            break;
        }
    }
    Determination::known(None)
}

pub(crate) fn is_list_item(line: &str) -> bool {
    let t = line.trim_start();
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || t.starts_with('・') {
        return true;
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    digits > 0
        && matches!(
            t[digits..].chars().next(),
            Some('.') | Some(')') | Some('．')
        )
}
