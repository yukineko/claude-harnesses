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
