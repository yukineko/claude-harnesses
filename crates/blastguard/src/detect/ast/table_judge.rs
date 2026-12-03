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
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::AstTableJudge);
    let (outcome, rule_id) = rules.evaluate_ast_table(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "an AST-table check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    super::super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// Facts of exactly one class word with the given texts.
pub(super) fn facts(class: &str, why: &str, detail: &str) -> AstTableFacts {
    AstTableFacts {
        classes: vec![class.to_string()],
        why: why.to_string(),
        detail: detail.to_string(),
    }
}
