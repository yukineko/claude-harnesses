//! The decision step shared by the written-script-file call sites
//! (`here_string_file.rs`, `echo_script_file.rs`; script-file-migrate,
//! 2026-12-01): facts in, the engine's verdict out. Holds no judgment itself;
//! the verdict, its reason and the rule id come from `rules/script_file.toml`.

use crate::detect::Decision;
use crate::facts::script_file::{class, ScriptFileFacts};
use crate::ruleengine::{Family, Outcome, RuleSet};

/// A re-analysis result reported as a class word and the reason text it carries.
pub(super) fn payload_class(d: &Decision) -> (&'static str, String) {
    match d {
        Decision::Allow => (class::PAYLOAD_CLEAR, String::new()),
        Decision::Ask(r) => (class::PAYLOAD_ASK, r.clone()),
        Decision::Deny(r) => (class::PAYLOAD_DENY, r.clone()),
    }
}

/// Evaluate one written-file fact with the bundled rules and record the outcome
/// for the shadow composition (the collector tee shares). An outcome the rules
/// do not cover is an Ask, never an Allow; a rule-load failure is a Deny.
pub(super) fn decide(tool: &'static str, class: &str, detail: String) -> Decision {
    decide_shaped(tool, class, detail, String::new())
}

/// [`decide`] with the write's shape sentence carried as the `shape` fact
/// (`{script.shape}` in the rule's reason).
pub(super) fn decide_shaped(
    tool: &'static str,
    class: &str,
    detail: String,
    shape: String,
) -> Decision {
    let facts = ScriptFileFacts {
        tool,
        classes: vec![class.to_string()],
        detail,
        shape,
    };
    let (outcome, rule_id) = RuleSet::bundled_for(Family::ScriptFile).evaluate_script_file(&facts);
    let decision = match outcome {
        Outcome::Covered(d) => d,
        Outcome::NotCovered => Decision::ask(
            "a written script file was not covered by any declarative rule; blastguard refuses to guess",
        ),
        Outcome::Undetermined(why) => Decision::ask(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}
