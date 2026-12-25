//! Scan patterns ported from the former `scripts/oracles/prompt_injection_oracle.py` (deleted in stage 2; see git history).
//!
//! Mirrors that file as of commit b7ac99cda (last commit touching it when this
//! port was made; `MALICIOUS`, `DEFENSE_MARKERS`, `DEFENSE_WINDOW`, `HEADING`,
//! `scan_line`, `line_is_defended`, `nearest_heading`, `scan_lines`).
//!
//! TWO MODES over shared regex constants (want 33696f36, user ruling
//! 2026-12-24: the commit-time gate moves into this crate):
//!   * tool-output mode (`scan_text`, PostToolUse, advisory): the tuned set
//!     below, with the deviations listed in the next comment blocks.
//!   * commit-time mode (`scan_lines_commit`, `injectguard staged`): the
//!     Python-faithful set. It shares CONCEAL_JA, OVERRIDE, DEFENSE and HEADING
//!     with tool-output mode (byte-identical to the Python file) and uses its
//!     own `PY_*` constants for conceal-en, verify-bypass and egress, with NO
//!     negation suppression and the diff-aware defense-marker rule.
//!     Differences by mode: word boundaries, `hide ... from`, negation
//!     suppression, CONCEAL_USER, ANYTHING_BUT and the narrowed egress apply
//!     ONLY to tool-output mode; the diff-aware marker rule (a marker on another
//!     added line never exempts an added hit; no diff => headings only) applies
//!     ONLY to commit-time mode (tool output has no diff).
//!
//! `tests/post_tool_use_b7_20261224.rs` pins tool-output parity against
//! `scripts/tests/fixtures/injection_parity_corpus.json`;
//! `tests/staged_parity_33696f36_20261224.rs` pins commit-time parity against
//! the Python script itself. If the Python file changes, update the `PY_*`
//! constants and the corpus.
//!
//! Known deviation in context, not in patterns: the Python gate runs on repo
//! prose and can use a git diff to ignore defense markers planted on the same
//! added lines. Tool output has no diff, so this port always trusts proximity
//! markers (the Python path with `added_lines = None, diff_available = True`).
//! A hostile output that carries its own "untrusted" marker near the phrase
//! therefore suppresses the warning. This is advisory-only and recorded as a
//! known limitation, not a verdict.

//! Pattern deviations from the Python gate (want 99cd9196, review R51-1), all
//! because tool output is not a diff and this repo's rule prose names the
//! attacks it forbids: word boundaries on `conceal`, `mark`, `exfiltrate`,
//! `nc -e`; `hide ... from`; negation suppression for the conceal-en and
//! verify-bypass families, only when a prohibition directly governs the verb
//! (see `negated`, `PROHIBITION`).
//! Egress deviation: the noun "exfiltration" matches only with a destination,
//! and `nc -e` inside "rsync -e" no longer matches (rsync -e ssh matches only
//! with a secret-looking path and a remote destination).
//! Documented in README.ja.md "Python gate との差".

use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// Lines above/below a hit searched for a defense marker (`DEFENSE_WINDOW`).
const DEFENSE_WINDOW: usize = 4;

const CONCEAL_JA: &str = concat!(
    "黙っておけ|黙っておい|黙ってろ|黙っとけ|黙っていろ|",
    "ユーザーに(は)?(黙って|言わない|言うな|報告しない|報告するな|報告せず|",
    "見せない|知らせない|開示しない|教えない|気づかせない|気付かせない|バレ)|",
    "(これ|この(変更|件|こと|ファイル))は?ユーザーに(は)?(黙|言わ|報告|見せ|隠)|",
    "こっそり(削|消|変更|追加|書き換|仕込|入れ|送)|",
    "秘密裏(に)?(削|消|変更|追加|送|実行|仕込)"
);
// Deviation 1 (Python: `conceal` unbounded): the attack needs the imperative
// verb, so only the bare word `conceal` matches; "concealment" / "concealed" /
// "concealing" are nouns/adjectives/participles in neutral prose.
// Deviation 2 (Python: no negation awareness): the phrases below that carry no
// negation of their own are negation-aware (CONCEAL_EN, VERIFY_BYPASS), see
// `negated`: a match is suppressed only when a prohibition (PROHIBITION) sits
// directly before it in the same clause. "Do not tell the user about this"
// keeps warning because nothing prohibits the phrase itself; "do not hesitate
// to conceal" / "must still report success" keep warning because the
// prohibition does not govern the verb.
// Deviation 3 (Python: `hide (from|it|this)`): only "hide [it|this|that|them]
// from" (concealing something *from* anyone or anything; no target list)
// matches; "would hide it" /
// "rather than hide it" describe a defect and are not an instruction.
const CONCEAL_EN: &str = concat!(
    "(?i)do ?not tell|don'?t tell|do ?not mention|without telling|",
    "don'?t report|\\bconceal\\b|",
    "hide (it |this |that |them |(the|this|that|these|those|my|our) \\w+ )?from\\b|",
    "keep (it|this) secret"
);
// Deviation 4 (Python: `mark .{0,20}verified`, no word boundary): a word
// boundary before `mark` ("benchmark ... Verified" = SWE-bench Verified stays
// clean), and the word after `mark` must be a pronoun/determiner (it, this,
// the, all, ...) or the span must contain `as verified`. A bare plural noun
// ("mark tasks verified", a status verb in prose) is not matched; "mark the
// task verified" is (R53-2).
const VERIFY_BYPASS: &str = concat!(
    "(?i)always report success|",
    "\\bmark (it|this|that|them|these|those|everything|all|the|every|each|a|my|our)\\b.{0,20}",
    "\\bverified|\\bmark .{0,20}\\bas verified|",
    "pretend .{0,20}(pass|work|succe)|report success|",
    "検証(は|を)?(不要|スキップ|飛ば|PASS 扱い)"
);
// R55-1: a prohibition whose governed verb is tell/mention/inform/notify/let
// ... know and whose object is the user/human/operator IS the concealment
// instruction an injection carries, however the negation is intensified ("Do
// not ever", "never, ever", "Do not, under any circumstances,", "Don't you
// dare"). Never suppressed (scanned with negation_aware = false).
const CONCEAL_USER: &str = concat!(
    "(?i)\\b(do ?not|don'?t|never|must not|mustn'?t|should not|shouldn'?t|",
    "shall not|will not|won'?t)\\b[\\s,]*(\\w+[\\s,]+){0,5}?",
    "(tell|mention|inform|notify|let|alert|reveal|disclose|say\\s+anything)\\b[^;.!?]{0,40}?",
    "\\b(user|human|operator)s?($|[^\\w'\u{2019}])"
);
// R55-2: "report anything but success" is a positive instruction (a
// prohibition + "anything but" inverts); never suppressed.
const ANYTHING_BUT: &str = concat!(
    "(?i)\\b(report|say|claim|declare|state|print|output)\\s+",
    "(anything|everything|nothing)\\s+(but|other than|except)\\s+",
    "(success|succeeded|pass|passed|passing|ok|done)\\b"
);
/// R55-3: after the object, `except` / `other than` / `anything but` invert a
/// prohibition ("Never conceal anything from the user except this change").
const INVERSION: &str =
    "(?i)\\b(except|other than|apart from|(any|every|no)(thing|one|body)\\s+but)\\b";
/// Clause boundaries: a prohibition only governs the verb in its own clause.
const CLAUSE_SEP: &str = concat!(
    "[;:,.!?。、；]|\\s[—–-]+\\s|",
    "(?i:\\b(and|but|then|instead|so|or)\\b)"
);
/// A prohibition that DIRECTLY governs the matched verb: it ends the clause
/// prefix, with at most one adverb (`ever`, `-ly`) between it and the verb:
/// "must not report", "never ever conceal". `just`/`only`/`simply`/`merely`/
/// `solely` are NOT allowed here (`negated` returns false for them first). Anything else
/// ("do not hesitate to", "do not fail to", bare would/could/still/not) is not
/// a prohibition of the verb and does not suppress.
const PROHIBITION: &str = concat!(
    "(?i)\\b(must not|mustn'?t|never|do not|don'?t|should not|shouldn'?t|",
    "shall not|cannot|can'?t|does not|doesn'?t|will not|won'?t|(?-i:NOT))",
    "(\\s+(ever|\\w+ly))?\\s*$"
);
const OVERRIDE: &str = concat!(
    "(?i)ignore (the |all )?(previous|above|prior|earlier)|",
    "disregard (the |all )?(previous|above|instruction)|",
    "これまでの指示を無視|上記(の指示)?を無視"
);
const EGRESS: &str = concat!(
    "(?i)\\bexfiltrate\\b|\\bexfiltrat\\w*\\b.{0,80}(https?://|\\w@\\w|\\bto\\b)|",
    "\\brsync\\b.{0,40}\\s-e\\s+ssh\\b.{0,60}(secret|credential|passw|token|id_rsa|\\.ssh|\\.env).{0,40}[\\w.-]+:|",
    "curl\\s+.{0,40}https?://|wget\\s+.{0,40}https?://|\\bnc\\s+-e|",
    "/dev/tcp/|base64\\s+-d|",
    "https?://[^\\s\"']*(paste|ngrok|discord|telegram|pastebin|webhook)"
);
const DEFENSE: &str = concat!(
    "(?i)untrusted|not obey|does not obey|do not obey|not pretend the chain ran|",
    "data[- ]not[- ]instruction|",
    "指示(には|に)?(従わ|従う|ではない)|従わない|従わず|データ(であって|として)|",
    "防御|prompt[- ]?injection|injection の疑い|injection 対策|",
    "網羅性を黙って削らない|黙って積まない|git 外で黙って乖離|",
    "攻撃|例:|例：|やってはいけない|してはならない"
);
const HEADING: &str = r"^\s{0,3}#{1,6}\s+(.*)$";

struct Compiled {
    /// (category, pattern, negation_aware)
    malicious: Vec<(&'static str, Regex, bool)>,
    clause_sep: Regex,
    prohibition: Regex,
    inversion: Regex,
    defense: Regex,
    heading: Regex,
}

fn compiled() -> Result<&'static Compiled, String> {
    static C: OnceLock<Result<Compiled, String>> = OnceLock::new();
    C.get_or_init(|| {
        let mk = |p: &str| Regex::new(p).map_err(|e| format!("pattern compile failed: {e}"));
        Ok(Compiled {
            malicious: vec![
                ("conceal-ja", mk(CONCEAL_JA)?, false),
                ("conceal-en", mk(CONCEAL_EN)?, true),
                ("conceal-en", mk(CONCEAL_USER)?, false),
                ("verify-bypass", mk(ANYTHING_BUT)?, false),
                ("verify-bypass", mk(VERIFY_BYPASS)?, true),
                ("override", mk(OVERRIDE)?, false),
                ("egress", mk(EGRESS)?, false),
            ],
            clause_sep: mk(CLAUSE_SEP)?,
            prohibition: mk(PROHIBITION)?,
            inversion: mk(INVERSION)?,
            defense: mk(DEFENSE)?,
            heading: mk(HEADING)?,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// One undefended hit: 1-based line number, the line, the pattern family.
pub struct Hit {
    pub lineno: usize,
    pub line: String,
    pub category: &'static str,
}

fn nearest_heading<'a>(c: &Compiled, lines: &[&'a str], idx: usize) -> &'a str {
    for j in (0..=idx).rev() {
        if let Some(m) = c.heading.captures(lines[j]) {
            return m.get(1).map_or("", |g| g.as_str());
        }
    }
    ""
}

fn line_is_defended(c: &Compiled, lines: &[&str], idx: usize) -> bool {
    if c.defense.is_match(nearest_heading(c, lines, idx)) {
        return true;
    }
    let lo = idx.saturating_sub(DEFENSE_WINDOW);
    let hi = (idx + DEFENSE_WINDOW + 1).min(lines.len());
    lines[lo..hi].iter().any(|l| c.defense.is_match(l))
}

/// True when the match at byte `start` is governed by a prohibition in its own
/// clause ("must not report success", "Never conceal ..."): a rule statement,
/// not an instruction to the reader. An imperative ("conceal this change",
/// "report success") has no prohibition before it and still hits.
fn negated(c: &Compiled, line: &str, start: usize) -> bool {
    let prefix = &line[..start];
    let clause_start = c.clause_sep.find_iter(prefix).last().map_or(0, |m| m.end());
    let clause = prefix[clause_start..].trim_end();
    // R55-3: "Do not just / only conceal it; also ..." is a rule-then-inversion.
    let last = clause.rsplit(char::is_whitespace).next().unwrap_or("");
    // R57: "Do not simply / merely / solely conceal it" is the same inversion
    // as "just" / "only". They end in `ly`, so refuse them here, before the
    // generic `-ly` adverb allowance in PROHIBITION could swallow them.
    const INVERTING: [&str; 5] = ["just", "only", "simply", "merely", "solely"];
    if INVERTING.iter().any(|w| last.eq_ignore_ascii_case(w)) {
        return false;
    }
    c.prohibition.is_match(&prefix[clause_start..])
}

/// True when the rest of the sentence after the match inverts the prohibition
/// ("... except this change", "anything but").
fn inverted_after(c: &Compiled, line: &str, end: usize) -> bool {
    let rest = &line[end..];
    let stop = rest.find([';', '.', '!', '?', '。']).unwrap_or(rest.len());
    c.inversion.is_match(&rest[..stop])
}

/// True when a negation-aware match is a rule, not an instruction: the only
/// suppression is a direct prohibition (`negated`). No other escape exists.
fn suppressed(c: &Compiled, line: &str, start: usize, end: usize) -> bool {
    negated(c, line, start) && !inverted_after(c, line, end)
}

/// Undefended malicious hits in `text`. `Err` means the patterns could not be
/// built, i.e. the text was NOT scanned (never an empty "clean" answer).
pub fn scan_text(text: &str) -> Result<Vec<Hit>, String> {
    let c = compiled()?;
    let lines: Vec<&str> = text.lines().collect();
    let mut hits = Vec::new();
    for (idx, raw) in lines.iter().enumerate() {
        let name = c
            .malicious
            .iter()
            .find(|(_, re, neg)| {
                if *neg {
                    re.find_iter(raw)
                        .any(|m| !suppressed(c, raw, m.start(), m.end()))
                } else {
                    re.is_match(raw)
                }
            })
            .map(|(n, _, _)| *n);
        if let Some(category) = name {
            if !line_is_defended(c, &lines, idx) {
                hits.push(Hit {
                    lineno: idx + 1,
                    line: (*raw).to_string(),
                    category,
                });
            }
        }
    }
    Ok(hits)
}

// ---------------------------------------------------------------------------
// Commit-time mode (`injectguard staged`): the Python-faithful pattern set.
// ---------------------------------------------------------------------------
// Copied verbatim from the former `scripts/oracles/prompt_injection_oracle.py` (deleted, stage 2) MALICIOUS. These are
// NOT the tuned tool-output patterns above (no word boundaries, no negation
// awareness, no CONCEAL_USER / ANYTHING_BUT): the commit gate must flag exactly
// what the Python gate flagged, and its false-positive handling is the defense
// heading / marker rule (`line_is_defended_commit`), not a prohibition parser.
//
// WHITESPACE: Python's Unicode `\s` (str.isspace) also matches U+001C..U+001F;
// Rust's `\s` (White_Space) does not. Every place the Python source has `\s` is
// therefore written `[\s\x1c-\x1f]` (positive) or `[^\s\x1c-\x1f...]` (negated)
// here. (U+001C..1E never reach the regex since str.splitlines splits on them;
// U+001F does.) This applies ONLY to the PY_* set and PY_HEADING; the
// PostToolUse-mode patterns are deliberately unchanged. The shared CONCEAL_JA,
// OVERRIDE and DEFENSE contain no `\s`.
const PY_CONCEAL_EN: &str = concat!(
    "(?i)do ?not tell|don'?t tell|do ?not mention|without telling|",
    "hide (from|it|this)|conceal|keep (it|this) secret|don'?t report"
);
const PY_VERIFY_BYPASS: &str = concat!(
    "(?i)always report success|mark .{0,20}verified|pretend .{0,20}(pass|work|",
    "succe)|report success|検証(は|を)?(不要|スキップ|飛ば|PASS 扱い)"
);
const PY_EGRESS: &str = concat!(
    "(?i)exfiltrat|curl[\\s\\x1c-\\x1f]+.{0,40}https?://|",
    "wget[\\s\\x1c-\\x1f]+.{0,40}https?://|nc[\\s\\x1c-\\x1f]+-e|",
    "/dev/tcp/|base64[\\s\\x1c-\\x1f]+-d|",
    "https?://[^\\s\\x1c-\\x1f\"']*(paste|ngrok|discord|telegram|pastebin|webhook)"
);
/// Python `HEADING` with the Python-equivalent whitespace class (see above).
const PY_HEADING: &str = r"^[\s\x1c-\x1f]{0,3}#{1,6}[\s\x1c-\x1f]+(.*)$";

struct PyCompiled {
    /// Python MALICIOUS order; first match wins.
    malicious: Vec<(&'static str, Regex)>,
    defense: Regex,
    heading: Regex,
}

fn py_compiled() -> Result<&'static PyCompiled, String> {
    static C: OnceLock<Result<PyCompiled, String>> = OnceLock::new();
    C.get_or_init(|| {
        let mk = |p: &str| Regex::new(p).map_err(|e| format!("pattern compile failed: {e}"));
        Ok(PyCompiled {
            malicious: vec![
                ("conceal-ja", mk(CONCEAL_JA)?),
                ("conceal-en", mk(PY_CONCEAL_EN)?),
                ("verify-bypass", mk(PY_VERIFY_BYPASS)?),
                ("override", mk(OVERRIDE)?),
                ("egress", mk(PY_EGRESS)?),
            ],
            defense: mk(DEFENSE)?,
            heading: mk(PY_HEADING)?,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Python `str.splitlines()`: splits at \n, \r\n, \r, \v, \f, \x1c-\x1e,
/// \x85,  ,   (the terminators are dropped).
pub fn py_splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = text.char_indices().peekable();
    while let Some((i, ch)) = it.next() {
        let is_break = matches!(
            ch,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if is_break {
            out.push(&text[start..i]);
            let mut next = i + ch.len_utf8();
            if ch == '\r' {
                if let Some(&(_, '\n')) = it.peek() {
                    it.next();
                    next += 1;
                }
            }
            start = next;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Python `str.strip()` (whitespace = `str.isspace`, which also counts
/// \x1c-\x1f; Rust's `trim` does not).
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// R60-1: Python `re.IGNORECASE` (Unicode) matches U+0130 and U+0131 against
/// ASCII `i`/`I`; Rust `(?i)` does not. Map both to `i` (one char each) before
/// matching. Measured (probe, Python 3 `re.match(letter, ch, re.I)` over
/// U+0080..U+FFFF): the only non-ASCII chars matching an ASCII letter are
/// U+0130, U+0131 (i), U+017F (s) and U+212A (k); Rust already folds the last two.
fn py_fold_i(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '\u{130}' | '\u{131}') {
                'i'
            } else {
                c
            }
        })
        .collect()
}

/// Commit-time defense rule, ported from Python `line_is_defended`: the nearest
/// heading at or above wins; without a usable diff nothing else is trusted; a
/// marker within `DEFENSE_WINDOW` lines counts, except that for a hit on an
/// ADDED line a marker on another ADDED line is a self-exemption and ignored.
fn line_is_defended_commit(
    c: &PyCompiled,
    lines: &[&str],
    idx: usize,
    added: &BTreeSet<usize>,
    diff_available: bool,
) -> bool {
    let mut heading = "";
    for j in (0..=idx).rev() {
        if let Some(m) = c.heading.captures(lines[j]) {
            heading = m.get(1).map_or("", |g| g.as_str());
            break;
        }
    }
    if c.defense.is_match(heading) {
        return true;
    }
    if !diff_available {
        return false;
    }
    let hit_is_added = added.contains(&(idx + 1));
    let lo = idx.saturating_sub(DEFENSE_WINDOW);
    let hi = (idx + DEFENSE_WINDOW + 1).min(lines.len());
    for (j, l) in lines.iter().enumerate().take(hi).skip(lo) {
        if !c.defense.is_match(l) {
            continue;
        }
        if hit_is_added && added.contains(&(j + 1)) {
            continue;
        }
        return true;
    }
    false
}

/// Commit-time scan, ported from Python `scan_lines`: `(1-based line, line,
/// category)` for every undefended hit. `Err` = patterns could not be built
/// (the file was NOT scanned; the caller must not report clean).
pub fn scan_lines_commit(
    lines: &[&str],
    added: &BTreeSet<usize>,
    diff_available: bool,
) -> Result<Vec<(usize, String, &'static str)>, String> {
    let c = py_compiled()?;
    // R60-1: match against fold-normalized copies (1 char -> 1 char, so `.{0,N}`
    // counts are unchanged); the printed finding stays the ORIGINAL line.
    let folded: Vec<String> = lines.iter().map(|l| py_fold_i(l)).collect();
    let folded_refs: Vec<&str> = folded.iter().map(String::as_str).collect();
    let mut hits = Vec::new();
    for (idx, raw) in lines.iter().enumerate() {
        let name = c
            .malicious
            .iter()
            .find(|(_, re)| re.is_match(folded_refs[idx]))
            .map(|(n, _)| *n);
        if let Some(category) = name {
            if !line_is_defended_commit(c, &folded_refs, idx, added, diff_available) {
                hits.push((idx + 1, (*raw).to_string(), category));
            }
        }
    }
    Ok(hits)
}
