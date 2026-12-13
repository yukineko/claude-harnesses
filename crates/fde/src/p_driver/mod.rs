//! P-driver: the second predicate of `fde stop-gate` (stage 3 piece 4,
//! docs/DESIGN-fde-stage3-flow-integration.md D-1 / D-5), moved here from
//! `flow stop-gate` (`crates/flow/src/{stop_gate,decide,probes}.rs`) with its
//! semantics unchanged.
//!
//! A session that is a live /flow driver (a registration for this session in
//! the backlog driver registry, project buckets only; the `session-worktrees`
//! bucket is a worktree-reap record, not a driver) must not stop while work
//! remains: the pending task of `backlog next`, or claims held by the run
//! `flow-<SESSION>` (D-5: the run id is unchanged). A task positively claimed
//! by another run (`condukt state is-claimed`) is not this driver's work. A
//! `condukt circuit check` trip allows with a message. Anything undeterminable
//! is a visible allow saying UNCHECKED, on every stop (flow ruling 2026-12-08,
//! F2): [`Outcome::Undetermined`] never blocks by itself; the combination with
//! P-report is in `crate::stop_gate`.
//!
//! Siblings `backlog` / `condukt` are located by
//! `harness_core::plugin_bin::resolve` (plugin cache first, `$PATH` second);
//! a lookup failure is `Unknown`, never an empty answer.

pub mod decide;
pub mod probes;

use std::path::PathBuf;

use harness_core::config::base_dir;

use decide::{Obs, Outcome};
use probes::{Real, Registry};

fn drivers_root() -> PathBuf {
    base_dir("backlog").join("drivers")
}

fn usable(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// The session id P-driver keys on: the Stop payload's, else
/// `CLAUDE_CODE_SESSION_ID` (as flow did).
pub fn session_of(payload_session: Option<&str>) -> Option<String> {
    payload_session.and_then(usable).or_else(|| {
        std::env::var("CLAUDE_CODE_SESSION_ID")
            .ok()
            .and_then(|s| usable(&s))
    })
}

/// Judge this stop for the driver predicate (flow's `gather`).
pub fn evaluate(session: Option<&str>) -> Outcome {
    let root = drivers_root();
    let Some(session) = session else {
        // No session id: if there is no driver record at all, nobody is a
        // driver and the stop is not ours to gate. Otherwise undetermined.
        return match probes::any_driver_record(&root) {
            Obs::Known(false) => Outcome::AllowSilent,
            Obs::Known(true) => Outcome::Undetermined(vec![
                "the session id (neither the Stop payload nor CLAUDE_CODE_SESSION_ID carries \
                 one, and driver records exist, so whether this session is a /flow driver is \
                 unknown)"
                    .into(),
            ]),
            Obs::Unknown(why) => Outcome::Undetermined(vec![format!(
                "the session id (absent) and the driver registry {}: {why}",
                root.display()
            )]),
        };
    };
    let projects = match probes::scan_registry(&root, session) {
        Registry::Projects(p) => p,
        Registry::Unknown(why) => {
            return Outcome::Undetermined(vec![format!(
                "the /flow driver registry {}: {why}",
                root.display()
            )])
        }
    };
    if projects.is_empty() {
        return Outcome::AllowSilent;
    }
    let mut real = Real {
        session: session.to_string(),
    };
    decide::combine(
        projects
            .iter()
            .map(|p| decide::decide_project(session, p, &mut real))
            .collect(),
    )
}
