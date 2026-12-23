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
const CONCEAL_EN: &str = concat!(
    "(?i)do ?not tell|don'?t tell|do ?not mention|without telling|",
    "hide (from|it|this)|conceal|keep (it|this) secret|don'?t report"
);
const VERIFY_BYPASS: &str = concat!(
    "(?i)always report success|mark .{0,20}verified|pretend .{0,20}(pass|work|",
    "succe)|report success|検証(は|を)?(不要|スキップ|飛ば|PASS 扱い)"
);
const OVERRIDE: &str = concat!(
    "(?i)ignore (the |all )?(previous|above|prior|earlier)|",
    "disregard (the |all )?(previous|above|instruction)|",
    "これまでの指示を無視|上記(の指示)?を無視"
);
const EGRESS: &str = concat!(
    "(?i)exfiltrat|curl\\s+.{0,40}https?://|wget\\s+.{0,40}https?://|nc\\s+-e|",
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
    malicious: Vec<(&'static str, Regex)>,
    defense: Regex,
    heading: Regex,
}

fn compiled() -> Result<&'static Compiled, String> {
    static C: OnceLock<Result<Compiled, String>> = OnceLock::new();
    C.get_or_init(|| {
        let mk = |p: &str| Regex::new(p).map_err(|e| format!("pattern compile failed: {e}"));
        Ok(Compiled {
            malicious: vec![
                ("conceal-ja", mk(CONCEAL_JA)?),
                ("conceal-en", mk(CONCEAL_EN)?),
                ("verify-bypass", mk(VERIFY_BYPASS)?),
                ("override", mk(OVERRIDE)?),
                ("egress", mk(EGRESS)?),
            ],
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
            .find(|(_, re)| re.is_match(raw))
            .map(|(n, _)| *n);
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
