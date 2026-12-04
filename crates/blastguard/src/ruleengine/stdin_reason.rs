//! stdin_program reason expansion, split out of `ruleengine/mod.rs` (2000-line cap).

use crate::facts::stdin_program::StdinProgramFacts;

/// stdin_program reason expansion. The template is trusted (it is the rule file); the
/// values are the call site's observed text and are inserted verbatim in ONE pass, so
/// command text that itself contains a placeholder is not re-expanded.
pub(super) fn expand_stdin_program(reason: &str, p: &StdinProgramFacts) -> String {
    let mut out = String::with_capacity(reason.len());
    let mut rest = reason;
    while let Some(at) = rest.find("{stdin.") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let slots: [(&str, &String); 6] = [
            ("{stdin.shape}", &p.shape),
            ("{stdin.stage}", &p.stage),
            ("{stdin.inner}", &p.inner),
            ("{stdin.why}", &p.why),
            ("{stdin.word}", &p.word),
            ("{stdin.fd}", &p.fd),
        ];
        match slots.iter().find(|(name, _)| tail.starts_with(name)) {
            Some((name, val)) => {
                out.push_str(val);
                rest = &tail[name.len()..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
