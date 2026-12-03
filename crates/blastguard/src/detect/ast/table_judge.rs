//! The call-site judge of family C9 AstTableJudge: hands the facts an AST-table
//! judge observed to the bundled `rules/ast_table.toml` and records the outcome
//! for shadow composition. This is the only place `ast/mod.rs`, `cargo_floor.rs`
//! and `judge/deny_targets.rs` get a `Decision` from for their Ask / Deny forms;
//! what an observation MEANS (deny / ask, and the reason text) lives in the
//! rules, never in the analysers.

use crate::facts::ast_table::AstTableFacts;
use crate::model::Decision;

/// Evaluate `facts` with the bundled ast_table rules. A record no rule covers
/// (or an engine that could not decide) is refused (Deny): cannot-determine
/// resolves to the restrictive side.
pub(super) fn judge(facts: &AstTableFacts) -> Decision {
    let (decision, rule_id) = decide(facts);
    // The deny-target undetermined Ask restates a B.1 target value Table B has
    // already asked about (deny_target_verdict doc), and the collector keeps the
    // last of equal rank: when a blocking outcome is already recorded, record
    // nothing so the earlier rule's id stays the shadow view. Verdicts are
    // unaffected (only the shadow record is skipped).
    let restates = facts
        .classes
        .iter()
        .any(|c| c == crate::facts::ast_table::class::DENY_TARGET_UNDETERMINED)
        && matches!(decision, Decision::Ask(_))
        && super::super::tee::callsite_blocking_outcome_recorded();
    if !restates {
        super::super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    }
    decision
}

/// [`judge`] without recording the outcome for shadow composition. The B.5 / S5
/// layers speculate: a verdict they build may be discarded by their caller, and a
/// recorded discarded Ask would tighten the composed verdict (a behavior change).
pub(super) fn judge_unrecorded(facts: &AstTableFacts) -> Decision {
    decide(facts).0
}

fn decide(facts: &AstTableFacts) -> (Decision, Option<String>) {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::AstTableJudge);
    let (outcome, rule_id) = rules.evaluate_ast_table(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "an AST-table check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    (decision, rule_id)
}

/// Facts of exactly one class word with the given texts.
pub(super) fn facts(class: &str, why: &str, detail: &str) -> AstTableFacts {
    AstTableFacts {
        classes: vec![class.to_string()],
        why: why.to_string(),
        detail: detail.to_string(),
    }
}
