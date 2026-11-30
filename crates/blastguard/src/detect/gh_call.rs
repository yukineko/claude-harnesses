use super::{has_unresolvable_expansion, normalized_command, Decision};
use crate::facts::gh::{extract_args, GhTok};
use crate::ruleengine::{Outcome, RuleSet};
use harness_core::verdict::Determination;

/// Judge one `gh` invocation (`rest` = its arguments, after wrapper and
/// shell-string unwrapping) with the declarative rules in `rules/gh.toml`.
///
/// This function holds no judgment of its own: it turns the tokens into facts
/// (`facts::gh`), asks the engine, and maps the engine's outcome onto a
/// [`Decision`]. An engine outcome that is not a rule decision resolves to Ask
/// (cannot determine -> restrictive side).
pub(super) fn gh_verdict(rest: &[&str]) -> Decision {
    let toks: Vec<GhTok> = rest
        .iter()
        .map(|t| GhTok {
            raw: (*t).to_string(),
            norm: normalized_command(t),
            expanded: has_unresolvable_expansion(t),
            unreadable: has_unresolvable_expansion(t) || t.contains(['(', ')', '*', '?', '[', '{']),
        })
        .collect();
    let facts = match extract_args(&toks) {
        Determination::Known(f) => Determination::Known(Some(f)),
        Determination::Undetermined(u) => Determination::Undetermined(u),
    };
    match RuleSet::bundled_gh().evaluate_gh_with_rule_id(&facts).0 {
        Outcome::Covered(d) => d,
        Outcome::Undetermined(why) => Decision::ask(why),
        Outcome::NotCovered => {
            Decision::ask("gh: no declarative rule covers this command; confirm with the user")
        }
    }
}
