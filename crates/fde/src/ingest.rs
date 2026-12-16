//! `fde ingest check`: deterministic check that the quotes in a candidate
//! requirements file (`req.md`) and a questions file (`questions.md`) exist
//! verbatim at the cited lines of the customer source documents.
//!
//! Three-valued: [`Outcome::Consistent`] (exit 0), [`Outcome::Violations`]
//! (exit 1, one line per finding) and [`Outcome::Undetermined`] (exit 2).
//! Pure: reads only the given files, touches no target and no state dir.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Result of a check. There is deliberately no `From<bool>`.
#[must_use]
#[derive(Debug)]
pub enum Outcome {
    Consistent,
    Violations(Vec<String>),
    Undetermined(String),
}

const QUOTE_PREFIX: &str = "> [src:";
const NONE_LINE: &str = "質問なし";

/// One parsed `> [src: FILE:N(-M)] TEXT` line.
struct Quote {
    file: String,
    start: u64,
    end: u64,
    text: String,
}

fn read_text(p: &Path, what: &str) -> Result<String, String> {
    match std::fs::read(p) {
        Ok(b) => {
            String::from_utf8(b).map_err(|_| format!("{what} {} is not valid UTF-8", p.display()))
        }
        Err(e) => Err(format!("{what} {} is unreadable: {e}", p.display())),
    }
}

/// Split on `\n`, drop each trailing `\r`, do not count the empty last line a
/// trailing newline produces.
fn split_lines(s: &str) -> Vec<String> {
    let mut v: Vec<String> = s
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    if s.is_empty() || s.ends_with('\n') {
        v.pop();
    }
    v
}

fn parse_num(s: &str) -> Result<u64, String> {
    let t = s.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("line number {s:?} is not a number"));
    }
    t.parse::<u64>()
        .map_err(|_| format!("line number {s:?} cannot be parsed (overflow)"))
}

/// Parse a line already known to start with [`QUOTE_PREFIX`].
fn parse_quote(line: &str) -> Result<Quote, String> {
    let rest = line.get(QUOTE_PREFIX.len()..).unwrap_or("");
    let close = rest
        .find(']')
        .ok_or_else(|| format!("quote line lacks `]`: {line}"))?;
    let inside = rest.get(..close).unwrap_or("");
    let text = rest.get(close + 1..).unwrap_or("");
    let (file, spec) = inside
        .rsplit_once(':')
        .ok_or_else(|| format!("quote line lacks FILE:N: {line}"))?;
    let file = file.trim();
    if file.is_empty() {
        return Err(format!("quote line has an empty file name: {line}"));
    }
    let (start, end) = match spec.split_once('-') {
        Some((a, b)) => (parse_num(a)?, parse_num(b)?),
        None => {
            let n = parse_num(spec)?;
            (n, n)
        }
    };
    Ok(Quote {
        file: file.to_string(),
        start,
        end,
        text: text.trim().to_string(),
    })
}

fn basename(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

/// `Ok(None)` = matches, `Ok(Some)` = finding, `Err` = undetermined.
fn verify(q: &Quote, sources: &BTreeMap<String, Vec<String>>) -> Result<Option<String>, String> {
    let lines = sources
        .get(&basename(&q.file))
        .ok_or_else(|| format!("quote cites {:?} which matches no --source", q.file))?;
    if q.text.is_empty() {
        return Ok(Some("empty quote text".into()));
    }
    if q.start == 0 || q.start > q.end {
        return Ok(Some(format!("invalid line range {}-{}", q.start, q.end)));
    }
    let total = lines.len() as u64;
    if q.end > total {
        return Ok(Some(format!(
            "line {} is beyond the end of {} ({total} lines)",
            q.end, q.file
        )));
    }
    // 1-based inclusive; bounds were checked above so the slice is in range.
    let (a, b) = (q.start as usize - 1, q.end as usize);
    let joined = lines.get(a..b).unwrap_or(&[]).join("\n");
    if joined.contains(&q.text) {
        Ok(None)
    } else {
        Ok(Some(format!(
            "text not found verbatim in {}:{}-{}",
            q.file, q.start, q.end
        )))
    }
}

fn describe(q: &Quote) -> String {
    format!("[src: {}:{}-{}] {}", q.file, q.start, q.end, q.text)
}

pub fn check(sources: &[PathBuf], req: &Path, questions: &Path) -> Outcome {
    match check_inner(sources, req, questions) {
        Ok(v) if v.is_empty() => Outcome::Consistent,
        Ok(v) => Outcome::Violations(v),
        Err(why) => Outcome::Undetermined(why),
    }
}

fn load_sources(
    sources: &[PathBuf],
    req: &Path,
    questions: &Path,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    let (req_c, q_c) = (canon(req), canon(questions));
    let (req_b, q_b) = (req.file_name(), questions.file_name());
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in sources {
        let sb = s.file_name();
        let name = sb
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("--source {} has no file name", s.display()))?;
        let sc = canon(s);
        let same_path = sc.is_some() && (sc == req_c || sc == q_c);
        if same_path || sb == req_b || sb == q_b {
            return Err(format!(
                "--source {} is the same file as --req/--questions",
                s.display()
            ));
        }
        if map.contains_key(&name) {
            return Err(format!("duplicate --source basename {name:?}"));
        }
        let text = read_text(s, "--source")?;
        map.insert(name, split_lines(&text));
    }
    Ok(map)
}

/// A heading/question plus the quotes that follow it.
type Item = (String, Vec<Quote>);

fn check_inner(sources: &[PathBuf], req: &Path, questions: &Path) -> Result<Vec<String>, String> {
    if sources.is_empty() {
        return Err("at least one --source is required".into());
    }
    let map = load_sources(sources, req, questions)?;
    let mut findings: Vec<String> = Vec::new();

    // ---- req.md ----
    let req_text = read_text(req, "--req")?;
    let mut cands: Vec<Item> = Vec::new();
    for line in split_lines(&req_text) {
        if let Some(h) = line.strip_prefix("## ") {
            cands.push((h.trim().to_string(), Vec::new()));
        } else if line.starts_with(QUOTE_PREFIX) {
            let q = parse_quote(&line)?;
            match cands.last_mut() {
                Some((_, qs)) => qs.push(q),
                None => return Err(format!("quote before the first `## ` heading: {line}")),
            }
        }
    }
    if cands.is_empty() {
        return Err("--req has no `## ` candidate heading".into());
    }
    for (h, qs) in &cands {
        if qs.is_empty() {
            findings.push(format!("req: candidate {h:?}: no quote"));
        }
        for q in qs {
            if let Some(f) = verify(q, &map)? {
                findings.push(format!("req: candidate {h:?}: {}: {f}", describe(q)));
            }
        }
    }

    // ---- questions.md ----
    let bytes = match std::fs::read(questions) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            findings.push(format!("questions: {} does not exist", questions.display()));
            return Ok(findings);
        }
        Err(e) => {
            return Err(format!(
                "--questions {} is unreadable: {e}",
                questions.display()
            ))
        }
    };
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("--questions {} is not valid UTF-8", questions.display()))?;
    let mut qs: Vec<Item> = Vec::new();
    let mut none = false;
    for line in split_lines(&text) {
        if line.trim() == NONE_LINE {
            none = true;
        } else if let Some(t) = line.strip_prefix("- ") {
            qs.push((t.trim().to_string(), Vec::new()));
        } else if line.starts_with(QUOTE_PREFIX) {
            let q = parse_quote(&line)?;
            match qs.last_mut() {
                Some((_, v)) => v.push(q),
                None => return Err(format!("questions: quote before the first `- `: {line}")),
            }
        }
    }
    if qs.is_empty() && !none {
        findings.push("questions: neither a `- ` question nor a `質問なし` line".into());
    }
    if !qs.is_empty() && none {
        findings.push("questions: `質問なし` coexists with question lines".into());
    }
    for (t, v) in &qs {
        if v.is_empty() {
            findings.push(format!("questions: question {t:?}: no quote"));
        }
        for q in v {
            if let Some(f) = verify(q, &map)? {
                findings.push(format!("questions: question {t:?}: {}: {f}", describe(q)));
            }
        }
    }
    Ok(findings)
}
