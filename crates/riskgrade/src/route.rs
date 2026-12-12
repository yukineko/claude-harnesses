//! route: the single decision point for "the AI proceeds and records" versus
//! "a human confirms" (harness-askroute R2).
//!
//! [`route`] is a pure function of a [`Determination`] of a
//! [`RiskAssessment`]. Only a **measured, reversible** action proceeds
//! (whatever its risk tier: `route` decides *who is asked*, not whether the
//! outward execution gate fires -- that is `requires_gate()`'s job). A measured
//! irreversible action, and an action whose risk could not be determined,
//! both resolve to [`Route::Confirm`] (CLAUDE.md §3: cannot-determine resolves
//! to the restricted side).
//!
//! [`Route`] deliberately implements neither `Default` nor `From<bool>`, so a
//! caller cannot conjure a `Proceed` out of nothing or out of a self-claimed
//! boolean.

use crate::classify::RiskAssessment;
use harness_core::verdict::Determination;

/// Who resolves a decision.
#[must_use = "a Route must be acted on: Proceed records and continues, Confirm asks a human"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The action is measured and reversible: the AI proceeds and records.
    Proceed,
    /// The action is irreversible or its risk is undetermined: a human confirms.
    Confirm,
}

/// Decide who resolves an action. `Known(reversible)` proceeds; `Known(!reversible)`
/// and `Undetermined` confirm. Never consults the risk tier or any
/// caller-claimed reversibility.
pub fn route(assessment: Determination<RiskAssessment>) -> Route {
    match assessment {
        Determination::Known(a) => {
            if a.reversible {
                Route::Proceed
            } else {
                Route::Confirm
            }
        }
        Determination::Undetermined(_) => Route::Confirm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::Risk;

    #[test]
    fn truth_table() {
        let k = |risk, reversible| Determination::known(RiskAssessment { risk, reversible });
        assert_eq!(route(k(Risk::Low, true)), Route::Proceed);
        assert_eq!(route(k(Risk::High, true)), Route::Proceed);
        assert_eq!(route(k(Risk::Low, false)), Route::Confirm);
        assert_eq!(route(k(Risk::High, false)), Route::Confirm);
        assert_eq!(
            route(Determination::<RiskAssessment>::undetermined("x")),
            Route::Confirm
        );
    }
}
