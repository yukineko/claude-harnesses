//! Call site of the `analysis_limit` rule family (catalog C12, mig-c12-analysis-limit).
//!
//! Holds NO verdict of its own. A detect step that could not finish, or could
//! not trust, its analysis of the text records WHICH limit it hit (one class
//! word and the words the reason names) as an [`AnalysisLimitFacts`] and hands it
//! here; `rules/analysis_limit.toml` decides what the limit means (an Ask, or a
//! Deny for a budget spent at a position that may reach a system directory) and
//! carries the reason text. A record no rule covers, or one the engine cannot
//! decide, is refused (Ask): cannot-determine resolves to the restrictive side.

use super::Decision;
use crate::facts::analysis_limit::AnalysisLimitFacts;

/// Evaluate one observation with the bundled analysis-limit rules and record a
/// Deny outcome for shadow composition (an Ask is not recorded, see below).
pub(super) fn judge(facts: &AnalysisLimitFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::AnalysisLimit);
    let (outcome, rule_id) = rules.evaluate_analysis_limit(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "an analysis-limit check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    // Only a Deny joins the shadow collector. An analysis-limit Ask is a refusal
    // to guess, not a finding about the command (`Decision::Ask`, model.rs), and
    // the collector keeps the LAST of equal-rank outcomes: recording it would
    // re-attribute a command another family's rule already asked about (egress,
    // stdin_program) to `analysis-limit-*`. The Ask itself is returned inline and
    // is part of the legacy decision the shadow composition starts from.
    if decision.is_deny() {
        super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    }
    decision
}

/// [`judge`] for a limit whose reason names nothing from the call site.
pub(super) fn judge_class(class: &str) -> Decision {
    judge(&AnalysisLimitFacts::new(class))
}

/// [`judge`] for a limit whose reason names one `head` word.
pub(super) fn judge_head(class: &str, head: &str) -> Decision {
    let mut facts = AnalysisLimitFacts::new(class);
    facts.head = head.to_string();
    judge(&facts)
}
