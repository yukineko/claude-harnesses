//! The fixed vocabulary (A1). Wording lives in `data/vocab.toml`, embedded at
//! build time; this module only parses it. A vocabulary that cannot be parsed
//! is "cannot determine" for the caller, never an empty (= always-clean) one.

use serde::Deserialize;

const EMBEDDED: &str = include_str!("../data/vocab.toml");

#[derive(Debug, Clone, Deserialize)]
pub struct Vocab {
    pub question_marks: Vec<String>,
    pub trailing_ignored: String,
    pub decision_heading_terms: Vec<String>,
    pub none_markers: Vec<String>,
    pub none_qualifiers: Vec<String>,
    pub request_markers: Vec<String>,
    pub closing_markers: Vec<String>,
    pub remaining_work_terms: Vec<String>,
    pub done_qualifiers: Vec<String>,
    pub negation_markers: Vec<String>,
    pub terminal_markers: Vec<String>,
}

impl Vocab {
    pub fn embedded() -> Result<Vocab, String> {
        Self::parse(EMBEDDED)
    }

    pub fn parse(src: &str) -> Result<Vocab, String> {
        let v: Vocab = toml::from_str(src).map_err(|e| format!("vocabulary unparseable: {e}"))?;
        // An empty list would silently disable that signal: refuse it.
        if v.question_marks.is_empty()
            || v.decision_heading_terms.is_empty()
            || v.remaining_work_terms.is_empty()
            || v.negation_markers.is_empty()
            || v.request_markers.is_empty()
            || v.closing_markers.is_empty()
            || v.terminal_markers.is_empty()
        {
            return Err("vocabulary has an empty signal list (would never fire)".to_string());
        }
        Ok(v)
    }
}
