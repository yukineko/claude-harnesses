//! The `rm` call site's decision step (rm-migrate, 2026-12-01): facts in
//! ([`super::rm_facts_literal`] and the pre-operand stages), the engine's
//! verdict out. Split from `rm.rs` (file-growth cap). Holds no judgment itself.

use super::{
    ast_operand_variants, has_glob_meta, has_unquoted_glob, is_short_flag, new_layer,
    rm_facts_literal, rm_is_recursive, rm_operand_words,
};
use crate::detect::Ctx;
use crate::facts::rm::{class, RmFacts};
use crate::model::Decision;

/// The decision for one `rm` reading: [`rm_facts_literal`] (path classification by
/// the existing classifiers, reported as words) evaluated by the bundled rm
/// rules (`rules/rm.toml`). Holds no judgment itself; the verdict, its reason
/// and the rule id come from the engine (rm-migrate, 2026-12-01). The outcome
/// is also recorded for [`crate::detect::tee::collect_tee_outcome`] (shadow composition).
pub(in crate::detect) fn rm_decision(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    rm_decision_recording(rest, ctx, true)
}

/// Evaluate one facts record with the bundled rm rules. `record` also pushes
/// the outcome to the shadow collector.
fn eval_rm_facts(facts: &RmFacts, record: bool) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Rm);
    let (outcome, rule_id) = rules.evaluate_rm(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        // An undecided rm is refused, never allowed.
        crate::ruleengine::Outcome::NotCovered => {
            Decision::ask("rm was not covered by any declarative rule; blastguard refuses to guess")
        }
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    if record {
        crate::detect::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    }
    decision
}

/// The reason text of a classifier's verdict (the engine rule renders it as
/// `{rm.detail}`, so the path names and `SYSTEM_HARM_MARK` survive).
pub(super) fn decision_reason(d: &Decision) -> String {
    match d {
        Decision::Allow => String::new(),
        Decision::Ask(r) | Decision::Deny(r) => r.clone(),
    }
}

/// `-d` / `--dir` (a short-flag cluster containing `d` unambiguously means `--dir`).
pub(super) fn rm_dir_flag(rest: &[&str]) -> bool {
    rest.iter()
        .any(|t| (is_short_flag(t) && t.contains('d')) || *t == "--dir")
}

/// A glob in an operand that can really expand: recursive / `-d`, or an unquoted glob.
pub(super) fn rm_is_wildcard(rest: &[&str], recursive: bool, dir_flag: bool) -> bool {
    rest.iter()
        .filter(|t| !t.starts_with('-'))
        .any(|o| has_glob_meta(o))
        && (recursive || dir_flag || rm_operand_words(rest).iter().any(|w| has_unquoted_glob(w)))
}

/// Facts for the stages decided before any operand is classified.
fn stage_facts(rest: &[&str], stage: &str, detail: String) -> RmFacts {
    let recursive = rm_is_recursive(rest);
    let dir = rm_dir_flag(rest);
    RmFacts {
        recursive,
        dir,
        wildcard: rm_is_wildcard(rest, recursive, dir),
        unplaced: false,
        classes: vec![stage.to_string()],
        detail,
    }
}

pub(in crate::detect) fn rm_decision_recording(
    rest: &[&str],
    ctx: &Ctx<'_>,
    record: bool,
) -> Decision {
    // Main-tree rule (baa5a2c4, `crate::main_tree`): a flat Deny.
    if let Some(why) = crate::main_tree::rm_refusal(ctx.scope, rest, ctx.raw_base.as_deref()) {
        return eval_rm_facts(
            &stage_facts(rest, class::MAIN_TREE, format!("rm: {why}")),
            record,
        );
    }
    // Ruling 14 replaced for `rm` (user ruling 2026-11-18): when the new
    // layer's verdict for this `rm` is Known — every target statically
    // resolved and in a Table C Allow class (Scratch / OwnWorktree) — the
    // legacy reading below may not raise it. Anything the new layer does not
    // decide keeps the legacy verdict exactly as before. See `new_layer`.
    if new_layer::known_allow(rest, ctx) {
        return eval_rm_facts(
            &stage_facts(rest, class::KNOWN_ALLOW, String::new()),
            record,
        );
    }
    // An operand spelled through an expansion the AST evaluator resolves
    // (task `migrate-path`): every combination of the paths it names is
    // judged as its literal spelling would be, the most restrictive verdict
    // winning. Anything unresolved keeps the text as is.
    if let Some(variants) = ast_operand_variants(rest) {
        let mut acc = crate::detect::VerdictAcc::default();
        for variant in &variants {
            let tokens: Vec<&str> = variant.iter().map(String::as_str).collect();
            let facts = rm_facts_literal(&tokens, ctx);
            if let Some(deny) = acc.record(eval_rm_facts(&facts, record)) {
                return deny;
            }
        }
        return acc.finish();
    }
    eval_rm_facts(&rm_facts_literal(rest, ctx), record)
}
