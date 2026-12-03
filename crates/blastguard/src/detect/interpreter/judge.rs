//! The call-site judge of family C7 Interpreter: hands the facts an analyser
//! observed to the bundled `rules/interpreter.toml` and records the outcome for
//! shadow composition. This is the only place the part-A analysers get a
//! `Decision` from; what an observation MEANS (deny / ask, and the reason text)
//! lives in the rules, never in the analysers.

use super::super::Decision;
use crate::facts::interpreter::InterpreterFacts;

/// Evaluate `facts` with the bundled interpreter rules. A record no rule covers
/// (or an engine that could not decide) is refused (Deny): cannot-determine
/// resolves to the restrictive side.
pub(super) fn judge(facts: &InterpreterFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Interpreter);
    let (outcome, rule_id) = rules.evaluate_interpreter(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "an interpreter check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    super::super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}
