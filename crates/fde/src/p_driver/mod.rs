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
        // No registration record: lapse iff the marker says it registered.
        return lapse_check(session);
    }
    // c497e183 R1: this session is a registered driver and is stopping, so it
    // is alive: refresh the heartbeat before judging, so a long wait on
    // background agents cannot let the registration age past the TTL.
    let hb_failures = heartbeat_all(session, &projects);
    let mut real = Real {
        session: session.to_string(),
    };
    let outcome = decide::combine(
        projects
            .iter()
            .map(|p| decide::decide_project(session, p, &mut real))
            .collect(),
    );
    with_heartbeat_failures(outcome, hb_failures)
}

/// Heartbeat each project; return one line per failure.
fn heartbeat_all(session: &str, projects: &[String]) -> Vec<String> {
    projects
        .iter()
        .filter_map(|p| match probes::heartbeat(session, p) {
            Obs::Known(()) => None,
            Obs::Unknown(why) => Some(format!(
                "`backlog driver heartbeat --session-id {session} --project {p}` failed: {why}"
            )),
        })
        .collect()
}

/// A heartbeat failure must not pass silently (decision, 2026-12-28, reversible):
/// a block stays a block with the failure appended; an allow becomes
/// `Undetermined` (a visible "allowed UNCHECKED" message), never a quiet allow.
fn with_heartbeat_failures(o: Outcome, fails: Vec<String>) -> Outcome {
    if fails.is_empty() {
        return o;
    }
    let note = format!(
        "driver heartbeat not refreshed (registration may lapse): {}",
        fails.join("; ")
    );
    match o {
        Outcome::Block(r) => Outcome::Block(format!("{r}\n{note}")),
        Outcome::Undetermined(mut u) => {
            u.push(note);
            Outcome::Undetermined(u)
        }
        Outcome::AllowSilent | Outcome::Allow(_) => Outcome::Undetermined(vec![note]),
    }
}

/// For the UserPromptSubmit hook: heartbeat every registration of `session`;
/// `Some(note)` when anything failed or could not be determined.
pub fn heartbeat_note(session: Option<&str>) -> Option<String> {
    let session = session?;
    match probes::scan_registry(&drivers_root(), session) {
        Registry::Projects(p) => {
            let f = heartbeat_all(session, &p);
            (!f.is_empty()).then(|| {
                format!(
                    "fde: driver heartbeat not refreshed (registration may lapse): {}",
                    f.join("; ")
                )
            })
        }
        Registry::Unknown(why) => Some(format!(
            "fde: driver heartbeat not refreshed: the registry could not be read ({why})"
        )),
    }
}

/// Per-session marker written by `backlog driver register`, removed only by
/// `unregister` (never by TTL reaping). Same slug as backlog's `session_slug`.
fn marker_path(session: &str) -> PathBuf {
    base_dir("backlog")
        .join("driver-markers")
        .join(format!("{}.marker", probes::session_slug(session)))
}

/// No registration record found for `session`. Marker present => the session
/// registered and the registration was reaped (lapse): BLOCK. No marker => it
/// never registered: not ours to gate. Marker unreadable => undetermined.
fn lapse_check(session: &str) -> Outcome {
    let path = marker_path(session);
    match harness_core::boundary::read_to_string(&path) {
        harness_core::verdict::Determination::Known(None) => Outcome::AllowSilent,
        harness_core::verdict::Determination::Known(Some(_)) => Outcome::Block(format!(
            "fde stop-gate (P-driver): this session registered as a backlog driver but its \
             registration has lapsed (reaped after the heartbeat TTL; marker {} remains). \
             A driver does not stop silently: re-register (`backlog driver register --session-id \
             {session} --project <project>`) and continue, or `backlog driver unregister` \
             (loop Step 4) if you are deliberately stopping.",
            path.display()
        )),
        harness_core::verdict::Determination::Undetermined(why) => {
            Outcome::Undetermined(vec![format!(
                "the driver marker {}: {}",
                path.display(),
                why.as_str()
            )])
        }
    }
}
