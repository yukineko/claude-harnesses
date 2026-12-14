//! fde-t21 R1: requirements that cannot be run on this OS.
//!
//! A requirement declaring `platforms` without the current OS, whose RED then
//! GREEN is not complete (no evidence, or RED without GREEN), is "not runnable
//! here (environment)": it is named in that section instead of `unmeasured`
//! (and `unresolved`) and still does not count as complete. A PASS-only or
//! RED-then-GREEN requirement keeps its usual treatment.

use super::*;
use std::collections::BTreeMap;

/// Requirement id -> declared platforms of the requirements not runnable here.
pub(super) fn not_runnable(
    spec: &RatifiedSpec,
    ev: &Evaluation,
) -> Determination<BTreeMap<String, Vec<String>>> {
    match crate::platforms::foreign_here(&spec.path, &spec.bytes) {
        Determination::Known(mut m) => {
            m.retain(|id, _| {
                ev.states.iter().any(|(i, st)| {
                    i == id && matches!(st, ReqState::Unmeasured | ReqState::Unresolved { .. })
                })
            });
            Determination::known(m)
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Why each incomplete requirement is incomplete (as [`incomplete_reason`]),
/// plus the `not runnable here (environment)` line when it applies.
pub(super) fn missing_reasons(
    spec: &RatifiedSpec,
    ev: &Evaluation,
) -> Determination<(Vec<String>, Option<String>)> {
    let nr = match not_runnable(spec, ev) {
        Determination::Known(m) => m,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let missing = ev
        .states
        .iter()
        .filter_map(|(id, st)| match nr.get(id) {
            Some(p) => Some(format!(
                "{id} (platforms {}, not runnable here)",
                p.join("/")
            )),
            None => incomplete_reason(id, st),
        })
        .collect();
    Determination::known((missing, crate::platforms::section_line(&nr)))
}

/// The reasons joined, followed by the section line (on its own line).
pub(super) fn joined(missing: &[String], section: &Option<String>) -> String {
    match section {
        Some(s) => format!("{}\n{s}", missing.join("; ")),
        None => missing.join("; "),
    }
}
