//! R3 (N6): the phase of a target for `fde run next`, from the same judgment
//! `verify` / `report` use ([`super::evaluated`] + [`super::check_history`]).
//!
//! Phases, earliest first: `begin` (not registered), `ratify` (registered but
//! unratified, or the spec changed after ratification), `red` (ratified; no
//! RED yet, or PASS only), `green` (RED recorded, a GREEN missing), `report`
//! (GREEN after RED). The overall phase is the earliest over the requirements;
//! it is `report` exactly when `verify` is clean. Anything `verify` could not
//! determine (corrupt ledger, history rule, zero requirements, legacy
//! ratification) is `Undetermined`: no phase is invented.

use std::path::Path;

use harness_core::verdict::Determination;

use super::{check_history, evaluated, ratify, state, Observed, ReqState, ResolvedTarget};

/// Phase names, in the order of the workflow.
pub const ORDER: [&str; 7] = [
    "begin",
    "ratify",
    "red",
    "green",
    "undetermined",
    "report",
    "deliver",
];

/// The overall phase and the per-requirement phases (empty for `begin` /
/// `ratify`: there is no ratified requirement set yet).
pub struct Phases {
    pub overall: &'static str,
    pub requirements: Vec<(String, &'static str)>,
    /// `depends_on` of each requirement (spec order); empty when no ratified set.
    pub deps: Vec<(String, Vec<String>)>,
}

fn rank(p: &str) -> usize {
    ORDER.iter().position(|x| *x == p).unwrap_or(0)
}

fn of_state(st: &ReqState) -> &'static str {
    match st {
        ReqState::GreenAfterRed { .. } | ReqState::GuardPass { .. } => "report",
        ReqState::Unresolved { .. } => "green",
        ReqState::Pass { .. } | ReqState::Unmeasured => "red",
        ReqState::Undetermined { .. } => "undetermined",
    }
}

#[track_caller]
pub fn phases(target: &ResolvedTarget, state_dir: &Path) -> Determination<Phases> {
    let reg = state::target_dir(state_dir, &target.state_key).join(ratify::REGISTRATION_FILE);
    match std::fs::symlink_metadata(&reg) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Determination::known(Phases {
                overall: "begin",
                requirements: Vec::new(),
                deps: Vec::new(),
            })
        }
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot tell whether the target is registered ({}): {e}",
                reg.display()
            ))
        }
    }
    match ratify::observe(target, state_dir) {
        Determination::Known(Observed::Unratified { .. }) => {
            return Determination::known(Phases {
                overall: "ratify",
                requirements: Vec::new(),
                deps: Vec::new(),
            })
        }
        Determination::Known(Observed::Ratified(_)) => {}
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    let (spec, ev) = match evaluated(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if let Determination::Undetermined(why) =
        check_history(target, &spec, &ev, crate::git::path_git)
    {
        return Determination::Undetermined(why);
    }
    let requirements: Vec<(String, &'static str)> = ev
        .states
        .iter()
        .map(|(id, st)| (id.clone(), of_state(st)))
        .collect();
    let overall = requirements
        .iter()
        .map(|(_, p)| *p)
        .min_by_key(|p| rank(p))
        .unwrap_or("red");
    // fde-delegate-all R7: a complete DELEGATED target has no confirmation
    // phase; the next step is `fde deliver`.
    let overall = if overall == "report" && spec.delegated.is_some() {
        "deliver"
    } else {
        overall
    };
    let deps = match super::requirement_graph_of(&spec.path, &spec.bytes) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    Determination::known(Phases {
        overall,
        requirements,
        deps,
    })
}
