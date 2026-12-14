//! fde-t11 R2: an app task is complete only with a smoke GREEN.
//!
//! The spec's task type (the `type: existing|new|legacy|web|harness`
//! assumption, the one intake already requires) decides whether the current
//! epoch must hold a GREEN of a `kind = "smoke"` requirement: existing, new,
//! legacy and web do; harness does not; a spec without the assumption does
//! not either (an old or `begin`-direct target would never complete), but
//! then the report and the completion review entry say so in one line instead
//! of passing silently. A human drops the need with `[smoke] required = false`
//! in target.toml (the model cannot write it). Two or more type assumptions,
//! an unknown type value, or an unreadable `[smoke]` table are `Undetermined`.
//!
//! The judgment lives here, in the body shared by `report` and `verify` (and
//! so by stall, stop-gate, push-grant and deliver), not in a display.

use super::*;

/// The line for a spec without a type assumption.
pub(crate) const NO_TYPE_LINE: &str = "起動確認: 課題の種類が無いので smoke を要求していない";
/// The line for a requirement a human removed in target.toml.
pub(crate) const HUMAN_OFF_LINE: &str = "起動確認: 人間が外した (target.toml)";

/// What the spec and target.toml say about the smoke need.
pub(super) struct Policy {
    /// A smoke GREEN is required for completion.
    pub required: bool,
    /// The one line the report (and the review entry) carries, if any.
    pub line: Option<&'static str>,
}

/// Read the task type and `[smoke]`. Any unreadable part is `Undetermined`.
pub(super) fn policy(
    state_dir: &Path,
    state_key: &str,
    spec: &RatifiedSpec,
) -> Determination<Policy> {
    let cfg = match crate::sandbox_cfg::load(state_dir, state_key) {
        Ok(c) => c,
        Err(r) => {
            return Determination::undetermined(format!("target.toml cannot be read: {}", r.0))
        }
    };
    let assumptions = match crate::delegate::read_assumptions(&spec.path, &spec.bytes) {
        Determination::Known(a) => a,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let types: Vec<String> = assumptions
        .iter()
        .filter_map(|a| {
            a.statement
                .trim_start()
                .strip_prefix("type:")
                .map(|v| v.trim().to_owned())
        })
        .collect();
    let needs = match types.as_slice() {
        [] => None,
        [t] if crate::intake::SPEC_TYPES.contains(&t.as_str()) => Some(t != "harness"),
        [t] => {
            return Determination::undetermined(format!(
                "the spec's `type: {t}` is not one of {}, so whether a smoke GREEN is needed \
                 cannot be decided",
                crate::intake::SPEC_TYPES.join(" | ")
            ))
        }
        many => {
            return Determination::undetermined(format!(
                "the spec has {} `type:` assumptions ({}), so whether a smoke GREEN is needed \
                 cannot be decided",
                many.len(),
                many.join(", ")
            ))
        }
    };
    let waived = cfg.smoke_waived();
    Determination::known(match (needs, waived) {
        (Some(true), false) => Policy {
            required: true,
            line: None,
        },
        (_, true) => Policy {
            required: false,
            line: Some(HUMAN_OFF_LINE),
        },
        (Some(false), false) => Policy {
            required: false,
            line: None,
        },
        (None, false) => Policy {
            required: false,
            line: Some(NO_TYPE_LINE),
        },
    })
}

/// Why the smoke GREEN is missing, or `None` when it is not needed or held.
pub(super) fn missing(
    p: &Policy,
    spec: &RatifiedSpec,
    ev: &Evaluation,
) -> Determination<Option<String>> {
    if !p.required {
        return Determination::known(None);
    }
    let smokes = match crate::kind::kinds_of(&spec.path, &spec.bytes) {
        Determination::Known(k) => k.smokes,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let held = ev
        .states
        .iter()
        .any(|(id, st)| smokes.contains_key(id) && matches!(st, ReqState::GreenAfterRed { .. }));
    Determination::known((!held).then(|| {
        "no `smoke` requirement has a GREEN in the current epoch (a task that builds an app needs \
         at least one `kind = \"smoke\"` requirement RED then GREEN; a PASS is not enough; a \
         human can set `[smoke] required = false` in target.toml)"
            .to_owned()
    }))
}

/// The line for the completion review entry (spec R2: a spec without a type
/// assumption is not passed silently). `None` when the entry needs no line.
pub fn review_line(
    state_dir: &Path,
    state_key: &str,
    spec: &RatifiedSpec,
) -> Determination<Option<&'static str>> {
    match policy(state_dir, state_key, spec) {
        Determination::Known(p) => Determination::known(p.line),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Every requirement is RED then GREEN and only the smoke GREEN is missing
/// (the case `fde run stall` shows as stalled instead of "not stalled").
pub fn smoke_gap(target: &ResolvedTarget, state_dir: &Path) -> Determination<bool> {
    let (spec, ev) = match evaluated(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match envnote::missing_reasons(&spec, &ev) {
        Determination::Known((m, _)) if m.is_empty() => {}
        Determination::Known(_) => return Determination::known(false),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    let p = match policy(state_dir, &target.state_key, &spec) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match missing(&p, &spec, &ev) {
        Determination::Known(m) => Determination::known(m.is_some()),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}
