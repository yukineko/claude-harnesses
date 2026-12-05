//! Call site of the variable-expansion ban (mig-c3-var-expansion-ban, catalog C3).
//!
//! The hook layer (`main.rs`, `varexp_overlay`) observes the shape with
//! [`harness_core::shellexp::scan_command`] and hands it here; the conclusion is
//! `rules/var_expansion_ban.toml`. This module holds no verdict of its own: a
//! record no rule covers, an Undetermined outcome, and unreadable rules are all
//! refused (Deny) — cannot determine resolves to the restrictive side.

use crate::facts::var_expansion_ban::{class, VarExpansionBanFacts};
use crate::model::Decision;
use crate::ruleengine::{Family, Outcome, RuleSet};

/// Replace the first `node <(` / `nodejs <(` whose command word starts a word
/// (line start, whitespace or a `;` `&` `|` `(` before it) with `node (` /
/// `nodejs (`. `None` when there is none. User ruling 2026-12-05: a `<(…)`
/// handed to bare node is not banned; the caller rescans the rewritten text, so
/// a `$` or any other process substitution is still `Forbidden`.
pub fn rewrite_node_proc_subst(text: &str) -> Option<String> {
    for word in ["nodejs <(", "node <("] {
        let mut from = 0usize;
        while let Some(p) = text.get(from..).and_then(|t| t.find(word)) {
            let at = from + p;
            // The command word may be path-spelled (`/usr/bin/node`, `./node`)
            // and the stage start is judged quote/escape-aware.
            let word_end = at + word.len() - " <(".len();
            let starts_word = text
                .get(..word_end)
                .is_some_and(crate::detect::list_split::node_is_consumer);
            if starts_word {
                let mut out = String::with_capacity(text.len());
                out.push_str(text.get(..at)?);
                out.push_str(&word.replace("<(", "("));
                out.push_str(text.get(at + word.len()..)?);
                return Some(out);
            }
            from = at + word.len();
        }
    }
    None
}

/// `scan_command` found the Bash command `Forbidden`; `detail` is its reason.
pub fn forbidden(detail: &str) -> Decision {
    let facts = VarExpansionBanFacts {
        classes: vec![class::FORBIDDEN.to_string()],
        detail: detail.to_string(),
    };
    let rules = RuleSet::bundled_for(Family::VarExpansionBan);
    match rules.evaluate_var_expansion_ban(&facts).0 {
        Outcome::Covered(d) => d,
        Outcome::NotCovered => Decision::deny(
            "a variable-expansion check matched no declarative rule; blastguard refuses to guess",
        ),
        Outcome::Undetermined(why) => Decision::deny(why),
    }
}
