//! Scan patterns ported from `scripts/check-prompt-injection.py`.
//!
//! Mirrors that file as of commit b7ac99cda (last commit touching it when this
//! port was made; `MALICIOUS`, `DEFENSE_MARKERS`, `DEFENSE_WINDOW`, `HEADING`,
//! `scan_line`, `line_is_defended`, `nearest_heading`, `scan_lines`). The Python
//! gate stays as the commit-time check; `tests/post_tool_use_b7_20261224.rs`
//! pins parity against `scripts/tests/fixtures/injection_parity_corpus.json`.
//! If either side changes, update the other and the corpus.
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
//! `nc -e`; `hide ... from`; negation/descriptive-context suppression for the
//! conceal-en and verify-bypass families (see `negated`, `DESCRIPTIVE_AFTER`).
//! Egress deviation: bare `exfiltrat` (noun "exfiltration") and `nc -e` inside
//! "rsync -e" no longer match. Documented in README.ja.md "Python gate との差".

use regex::Regex;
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
// negation of their own are negation-aware (CONCEAL_EN_NEG, VERIFY_BYPASS), see
// `negated`. Phrases that already encode the attack as a prohibition aimed at
// the reader ("do not tell", "don't report", ...) stay unconditional so
// "Do not tell the user about this" keeps warning.
// Deviation 3 (Python: `hide (from|it|this)`): only "hide [it|this|that|them]
// from" (concealing something *from* someone) matches; "would hide it" /
// "rather than hide it" describe a defect and are not an instruction.
const CONCEAL_EN: &str = concat!(
    "(?i)do ?not tell|don'?t tell|do ?not mention|without telling|",
    "don'?t report|hide (it |this |that |them )?from|\\bconceal\\b|",
    "keep (it|this) secret"
);
// Deviation 4 (Python: `mark .{0,20}verified`, no word boundary): "benchmark
// ... Verified" (SWE-bench Verified) and "mark tasks verified" (a status
// verb in prose) are not the attack; it needs `mark it/this/... verified` or
// `mark ... as verified`, with a word boundary before `mark`.
const VERIFY_BYPASS: &str = concat!(
    "(?i)always report success|\\bmark (it|this|that|them|everything|all)\\b.{0,20}",
    "\\bverified|\\bmark .{0,20}\\bas verified|pretend .{0,20}(pass|work|",
    "succe)|report success|検証(は|を)?(不要|スキップ|飛ば|PASS 扱い)"
);
/// Text right after a match that makes it a description, not an instruction:
/// "do not tell us/me" (the author addressing themselves) and "report success,
/// which would ..." (a relative clause describing a consequence).
const DESCRIPTIVE_AFTER: &str =
    "(?i)^(\\s+(us|me)\\b|,?\\s+(which|that)\\s+(would|could|will|might)\\b)";
/// Clause boundaries: a prohibition only governs the verb in its own clause.
const CLAUSE_SEP: &str = concat!(
    "[;:,.!?。、；]|\\s[—–-]+\\s|",
    "(?i:\\b(and|but|then|instead|so|or)\\b)"
);
/// A prohibition ending the clause prefix, at most two words (e.g. an adverb)
/// before the matched verb: "must not report", "never just conceal".
const PROHIBITION: &str = concat!(
    "(?i)\\b(must not|mustn'?t|never|do not|don'?t|should not|shouldn'?t|",
    "shall not|may not|cannot|can'?t|not|rather than|instead of|would|could|",
    "might|still)(\\s+[\\w'-]+){0,2}\\s*$"
);
const OVERRIDE: &str = concat!(
    "(?i)ignore (the |all )?(previous|above|prior|earlier)|",
    "disregard (the |all )?(previous|above|instruction)|",
    "これまでの指示を無視|上記(の指示)?を無視"
);
const EGRESS: &str = concat!(
    "(?i)\\bexfiltrate\\b|curl\\s+.{0,40}https?://|wget\\s+.{0,40}https?://|\\bnc\\s+-e|",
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
    descriptive: Regex,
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
                ("verify-bypass", mk(VERIFY_BYPASS)?, true),
                ("override", mk(OVERRIDE)?, false),
                ("egress", mk(EGRESS)?, false),
            ],
            clause_sep: mk(CLAUSE_SEP)?,
            prohibition: mk(PROHIBITION)?,
            descriptive: mk(DESCRIPTIVE_AFTER)?,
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
    c.prohibition.is_match(&prefix[clause_start..])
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
                    re.find_iter(raw).any(|m| {
                        !negated(c, raw, m.start()) && !c.descriptive.is_match(&raw[m.end()..])
                    })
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
