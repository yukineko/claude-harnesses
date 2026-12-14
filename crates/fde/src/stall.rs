//! fde-t8: `fde run stall [TARGET]` — is an unfinished registered target stalled?
//!
//! Detection and display only (no automatic resume, no budget). Two kinds:
//!
//! * `idle` — no progress for more than the idle limit. The last progress is
//!   the larger of the registration time and the newest `recorded_at` of the
//!   current epoch's evidence records (RED / GREEN / PASS, any author; records
//!   imported from another machine and records without a `recorded_at` do not
//!   count). An unratified target has no epoch: only its registration counts.
//! * `repeated_failure` — the `fde run classify` streak belongs to the current
//!   epoch and its count shrinks ([`classify::shrinks`]). The streak keeps only
//!   the latest requirement, so only that one can be seen.
//!
//! Output: `{"stalled", "reasons", "last_progress_at", "idle_limit_secs"}`;
//! exit 0 = not stalled (also: complete), 1 = stalled, 2 = undetermined.
//! Undetermined is never answered as "not stalled": a missing registration
//! time, an unreadable ledger / streak / `[stall]` config, an unknown clock,
//! a last progress in the future, or an unplaceable epoch all exit 2.
//!
//! The completion check is [`evidence::report`] (side-effect free; the same
//! verdict `fde report` and the stop gate use). This module never records a
//! review entry.
//!
//! The clock is the system clock. `FDE_TEST_NOW` (unix seconds) is read only
//! in a build with the `test-clock` cargo feature; the default build has no
//! code that reads it.

use std::path::Path;

use harness_core::verdict::{Determination, Verdict};
use serde_json::{json, Value};

use crate::ratify::{self, Observed};
use crate::target::ResolvedTarget;
use crate::{classify, delegate, evidence, run_driver};

/// The default idle limit, seconds.
pub const DEFAULT_IDLE_SECS: u64 = 3600;
/// The accepted range of `[stall] idle_secs`, inclusive.
const MIN_IDLE_SECS: u64 = 300;
const MAX_IDLE_SECS: u64 = 86_400;

/// Why a target is stalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// No progress for `idle_secs` (more than the limit), since `since`.
    Idle { idle_secs: u64, since: u64 },
    /// The streak of `req` reached the shrink threshold.
    RepeatedFailure { req: String, count: u32 },
    /// fde-t11: every requirement is RED then GREEN, only the smoke GREEN an
    /// app task needs is missing. Waiting cannot change that, so it is shown
    /// as stalled (never as "not stalled" or complete).
    SmokeMissing,
}

/// A determined stall judgement of an unfinished target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stall {
    pub reasons: Vec<Reason>,
    pub last_progress_at: u64,
    pub idle_limit_secs: u64,
}

/// The idle limit from `target.toml` `[stall] idle_secs` (default 3600).
/// A value outside 300..=86400, not an integer, a `stall` that is not a table,
/// or an unreadable file is `Undetermined`: never the default.
fn idle_limit(target: &ResolvedTarget, state_dir: &Path) -> Determination<u64> {
    let path = delegate::config_path(state_dir, &target.state_key);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Determination::known(DEFAULT_IDLE_SECS)
        }
        Err(e) => {
            return Determination::undetermined(format!("cannot read {}: {e}", path.display()))
        }
    };
    let table = match text.parse::<toml::Table>() {
        Ok(t) => t,
        Err(e) => {
            return Determination::undetermined(format!(
                "{} is not valid TOML: {e}",
                path.display()
            ))
        }
    };
    let stall = match table.get("stall") {
        None => return Determination::known(DEFAULT_IDLE_SECS),
        Some(toml::Value::Table(t)) => t,
        Some(other) => {
            return Determination::undetermined(format!(
                "{}: [stall] must be a table, found {}",
                path.display(),
                other.type_str()
            ))
        }
    };
    match stall.get("idle_secs") {
        None => Determination::known(DEFAULT_IDLE_SECS),
        Some(toml::Value::Integer(n)) => match u64::try_from(*n) {
            Ok(v) if (MIN_IDLE_SECS..=MAX_IDLE_SECS).contains(&v) => Determination::known(v),
            _ => Determination::undetermined(format!(
                "{}: [stall] idle_secs = {n} is outside {MIN_IDLE_SECS}..={MAX_IDLE_SECS}",
                path.display()
            )),
        },
        Some(other) => Determination::undetermined(format!(
            "{}: [stall] idle_secs must be an integer, found {}",
            path.display(),
            other.type_str()
        )),
    }
}

/// The current time, unix seconds. Under the `test-clock` feature a set
/// `FDE_TEST_NOW` replaces the system clock (an unparsable value is
/// undetermined).
fn now_secs() -> Determination<u64> {
    #[cfg(feature = "test-clock")]
    if let Some(raw) = std::env::var_os("FDE_TEST_NOW") {
        return match raw.to_str().and_then(|s| s.trim().parse::<u64>().ok()) {
            Some(v) => Determination::known(v),
            None => Determination::undetermined(format!(
                "FDE_TEST_NOW is not an unsigned integer: {raw:?}"
            )),
        };
    }
    match crate::ask::now_secs() {
        Some(v) => Determination::known(v),
        None => Determination::undetermined("the current time cannot be determined"),
    }
}

/// The stall judgement of a target already known to be unfinished.
pub fn judge_unfinished(target: &ResolvedTarget, state_dir: &Path) -> Determination<Stall> {
    let limit = match idle_limit(target, state_dir) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let now = match now_secs() {
        Determination::Known(n) => n,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let registered = match ratify::registered_at_secs(target, state_dir) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let observed = match ratify::observe(target, state_dir) {
        Determination::Known(o) => o,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    // (epoch string, newest record time) only for a ratified target.
    let (epoch, last_record) = match &observed {
        Observed::Ratified(spec) => match evidence::last_record_at(target, state_dir, spec) {
            Determination::Known(r) => (Some(run_driver::epoch_of_spec(spec)), r),
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        },
        Observed::Unratified { .. } => (None, None),
    };
    let last_progress_at = registered.max(last_record.unwrap_or(0));
    if last_progress_at > now {
        return Determination::undetermined(format!(
            "the last progress ({last_progress_at}) is later than the current time ({now}); \
             the clock or a recorded time is wrong"
        ));
    }
    let mut reasons = Vec::new();
    let idle_secs = now - last_progress_at;
    if idle_secs > limit {
        reasons.push(Reason::Idle {
            idle_secs,
            since: last_progress_at,
        });
    }
    if let Some(epoch) = epoch {
        match classify::read_streak(state_dir, &target.state_key) {
            Determination::Known(Some((e, req, class, count)))
                if e == epoch && classify::shrinks(&class, count) =>
            {
                reasons.push(Reason::RepeatedFailure { req, count });
            }
            Determination::Known(_) => {}
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        }
        match evidence::smoke_gap(target, state_dir) {
            Determination::Known(true) => reasons.push(Reason::SmokeMissing),
            Determination::Known(false) => {}
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        }
    }
    Determination::known(Stall {
        reasons,
        last_progress_at,
        idle_limit_secs: limit,
    })
}

/// The `停滞:` line shown by `fde report` and the stop gate for an unfinished
/// target: `None` when it is not stalled, the reasons when stalled, and
/// `停滞: 判定不能` with the reason when it cannot be determined.
pub fn display_line(target: &ResolvedTarget, state_dir: &Path) -> Option<String> {
    match judge_unfinished(target, state_dir) {
        Determination::Known(s) if s.reasons.is_empty() => None,
        Determination::Known(s) => Some(format!(
            "停滞: {}",
            s.reasons
                .iter()
                .map(|r| match r {
                    Reason::Idle { idle_secs, .. } => format!(
                        "進捗なし {} 分 (上限 {} 分)",
                        idle_secs / 60,
                        s.idle_limit_secs / 60
                    ),
                    Reason::RepeatedFailure { req, count } => {
                        format!("連続失敗 {req} が {count} 回")
                    }
                    Reason::SmokeMissing => "smoke 要件の GREEN が無い".to_owned(),
                })
                .collect::<Vec<_>>()
                .join("、")
        )),
        Determination::Undetermined(why) => Some(format!(
            "停滞: 判定不能 ({})",
            why.as_str().replace('\n', " ")
        )),
    }
}

fn reason_json(r: &Reason) -> Value {
    match r {
        Reason::Idle { idle_secs, since } => {
            json!({"kind": "idle", "idle_secs": idle_secs, "since": since})
        }
        Reason::RepeatedFailure { req, count } => {
            json!({"kind": "repeated_failure", "req": req, "count": count})
        }
        Reason::SmokeMissing => json!({"kind": "smoke_missing"}),
    }
}

/// `fde run stall`.
pub fn run(target: &ResolvedTarget, state_dir: &Path) -> i32 {
    // The idle limit is validated first: an invalid config is undetermined
    // even for a target that would otherwise read as complete.
    let limit = match idle_limit(target, state_dir) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return crate::undetermined(why),
    };
    match evidence::report(target, state_dir) {
        Determination::Known(r) => match r.verdict {
            Verdict::Clean(_) => {
                return crate::emit(
                    &json!({
                        "stalled": false,
                        "reasons": [],
                        "last_progress_at": Value::Null,
                        "idle_limit_secs": limit,
                    })
                    .to_string(),
                )
            }
            Verdict::Violation(_) => {}
            Verdict::Undetermined(why) => return crate::undetermined(why),
        },
        Determination::Undetermined(why) => return crate::undetermined(why),
    }
    match judge_unfinished(target, state_dir) {
        Determination::Known(s) => {
            let stalled = !s.reasons.is_empty();
            let out = json!({
                "stalled": stalled,
                "reasons": s.reasons.iter().map(reason_json).collect::<Vec<_>>(),
                "last_progress_at": s.last_progress_at,
                "idle_limit_secs": s.idle_limit_secs,
            });
            match crate::emit(&out.to_string()) {
                0 if stalled => crate::EXIT_NEGATIVE,
                other => other,
            }
        }
        Determination::Undetermined(why) => crate::undetermined(why),
    }
}
