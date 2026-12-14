//! R3 (N6): the deterministic run driver. `fde run next [TARGET]` says where
//! the run is; `fde run classify` says what a failed `fde evidence` means and
//! what to do next. fde starts no agent (assumption A5): it prints the phase /
//! class and the action, and the caller (the skill) acts on it.
//!
//! Output (one JSON object on stdout):
//!
//! * `next`: `{"phase": P, "requirements": [{"id", "phase"}, ...]}`, P in
//!   `begin | ratify | red | green | report`, plus `parallel`:
//!   `{"red": [ids], "green": [ids]}`, the requirements whose own phase is
//!   red / green in spec order (both empty when no ratified set); exit 0 whenever a phase was
//!   determined, exit 2 and no `phase` when not. `requirements` is empty for
//!   `begin` / `ratify` (no ratified requirement set yet).
//! * `classify`: `{"class", "action", "pattern_id", "matched_line", "count"}`
//!   plus `revise_target` for class `harness`; exit 0 when it classified
//!   (`undetermined` included, action `ask`), exit 2 and no `class` when its
//!   input is unusable (no `--output-file`, unreadable file, unreadable
//!   streak, target not registered, undeterminable ratification).
//! * `classify --success --req ID`: resets the streak of ID, exit 0.

use std::path::Path;

use harness_core::verdict::Determination;
use serde_json::json;

use crate::classify;
use crate::evidence;
use crate::ratify::{self, Observed, Provenance};
use crate::state;
use crate::target::ResolvedTarget;

/// Arguments of `fde run classify` after parsing.
pub struct ClassifyArgs<'a> {
    pub req: &'a str,
    pub success: bool,
    pub exit_code: Option<i32>,
    pub output_file: Option<&'a Path>,
}

/// `fde run next`.
pub fn next(target: &ResolvedTarget, state_dir: &Path) -> i32 {
    crate::claims::refresh_env(target, state_dir);
    let hidden = match crate::claims::hidden_for_caller(target, state_dir) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return crate::undetermined(why),
    };
    match evidence::phases(target, state_dir) {
        Determination::Known(p) => {
            let reqs: Vec<_> = p
                .requirements
                .iter()
                .map(|(id, ph)| json!({"id": id, "phase": ph}))
                .collect();
            let in_phase = |want: &str| -> Vec<&str> {
                p.requirements
                    .iter()
                    .filter(|(id, ph)| *ph == want && !hidden.contains(id))
                    .map(|(id, _)| id.as_str())
                    .collect()
            };
            // fde-delegate-all R8: a requirement is offered only when every
            // requirement it depends_on is finished (phase report). An
            // undetermined or unfinished dependency holds it back.
            let ready = |id: &str| -> bool {
                p.deps
                    .iter()
                    .find(|(d, _)| d == id)
                    .map(|(_, on)| {
                        on.iter().all(|dep| {
                            p.requirements
                                .iter()
                                .any(|(r, ph)| r == dep && *ph == "report")
                        })
                    })
                    .unwrap_or(true)
            };
            let offered = |want: &str| -> Vec<&str> {
                in_phase(want).into_iter().filter(|id| ready(id)).collect()
            };
            let parallel = json!({"red": offered("red"), "green": offered("green")});
            crate::emit(
                &json!({"phase": p.overall, "requirements": reqs, "parallel": parallel})
                    .to_string(),
            )
        }
        Determination::Undetermined(why) => crate::undetermined(why),
    }
}

/// The streak epoch: the ratification head and spec fingerprint. A new commit
/// followed by `fde ratify` (or a changed spec) starts a new epoch.
fn epoch(target: &ResolvedTarget, state_dir: &Path) -> Determination<String> {
    match ratify::observe(target, state_dir) {
        Determination::Known(Observed::Ratified(s)) => Determination::known(epoch_of_spec(&s)),
        // After a spec change the target reads as unratified, and that is
        // exactly when a spec-signal is classified: a stable marker.
        Determination::Known(Observed::Unratified { .. }) => {
            Determination::known("unratified".to_owned())
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The streak epoch string of a ratified spec (shared with `fde run stall`,
/// which compares it with the recorded streak's epoch).
pub(crate) fn epoch_of_spec(s: &ratify::RatifiedSpec) -> String {
    match &s.provenance {
        Provenance::Recorded { head, .. } => format!("{head}:{}", s.fingerprint),
        Provenance::Legacy => format!("legacy:{}", s.fingerprint),
    }
}

/// `fde run classify`.
pub fn classify(target: &ResolvedTarget, state_dir: &Path, a: &ClassifyArgs<'_>) -> i32 {
    if a.success {
        return match classify::reset(state_dir, &target.state_key, a.req) {
            Determination::Known(()) => 0,
            Determination::Undetermined(why) => crate::undetermined(why),
        };
    }
    let (Some(exit_code), Some(file)) = (a.exit_code, a.output_file) else {
        return crate::undetermined(
            "fde run classify needs --exit-code and --output-file (or --success)",
        );
    };
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            return crate::undetermined(format!(
                "cannot read the --output-file {}: {e}",
                file.display()
            ))
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    let reg = state::target_dir(state_dir, &target.state_key).join(ratify::REGISTRATION_FILE);
    match std::fs::symlink_metadata(&reg) {
        Ok(_) => {}
        Err(e) => {
            return crate::undetermined(format!(
                "the target is not registered, or its registration cannot be observed ({}): {e}; \
                 nothing is classified",
                reg.display()
            ))
        }
    }
    let epoch = match epoch(target, state_dir) {
        Determination::Known(e) => e,
        Determination::Undetermined(why) => return crate::undetermined(why),
    };
    let found = classify::classify_text(&text, exit_code);
    let count = match classify::record_signature(
        state_dir,
        &target.state_key,
        &epoch,
        a.req,
        &found,
        exit_code,
    ) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => return crate::undetermined(why),
    };
    let action = if classify::shrinks(found.class, count) {
        "shrink"
    } else {
        classify::action_of(found.class)
    };
    let mut out = json!({
        "class": found.class,
        "action": action,
        "pattern_id": found.pattern_id,
        "matched_line": found.matched_line,
        "count": count,
    });
    if let Some(t) = found.revise_target {
        out["revise_target"] = json!(t);
    }
    crate::emit(&out.to_string())
}
