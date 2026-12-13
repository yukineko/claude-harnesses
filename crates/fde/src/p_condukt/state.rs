use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// No action taken yet this session.
    #[default]
    Idle,
    /// Legacy: older versions blocked once with a /record prompt. Never
    /// written now; still read from old state files and treated as `Continuing`.
    RecordRequested,
    /// In the condukt/backlog continuation loop. Continues (blocks) as long as
    /// work is *progressing* — no cumulative call-count ceiling. Only a
    /// stalled-progress streak (`decide_progress` → `EscalateStuck`) escalates,
    /// and even then it stays visible (blocks) rather than silently standing
    /// down. The only legitimate stop is an empty pending/open set (→ `Done`).
    Continuing,
    /// All condukt tasks are done; no more blocking this session.
    Done,
}

/// Progress-based stop decision for one continuation branch (the condukt
/// pending set, or the backlog open queue). See `decide_progress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopDecision {
    /// Set is non-empty and either progressing (or the stuck streak has not yet
    /// reached the threshold) → block with a routine continuation message.
    Continue,
    /// Set is non-empty but the no-progress streak reached the threshold →
    /// block with a VISIBLE stuck/escalation message. (Never silently allows;
    /// the loop is not stopped — the next cycle still continues.)
    EscalateStuck,
    /// Set is empty (no remaining work ⇒ task complete) → allow (`Phase::Done`).
    /// This is the ONLY legitimate stop.
    DoneEmpty,
}

/// Progress-based stop judgement for a single continuation branch (the condukt
/// pending set, or the backlog open queue). Pure (no side effects) so it can be
/// unit-tested directly, and shared by both branches.
///
/// `current_set_size` is the current count of remaining work. `prev_set_size`
/// is the size observed at the previous Stop (`None` = first observation).
/// `streak` is the running count of consecutive no-progress observations.
///
/// Returns `(decision, next prev_set_size to persist, next streak to persist)`.
pub fn decide_progress(
    current_set_size: u32,
    prev_set_size: Option<u32>,
    streak: u32,
    stuck_threshold: u32,
) -> (StopDecision, Option<u32>, u32) {
    if current_set_size == 0 {
        return (StopDecision::DoneEmpty, Some(0), 0);
    }
    let progressed = match prev_set_size {
        None => true, // first observation counts as progress → continue
        Some(prev) => current_set_size < prev,
    };
    if progressed {
        (StopDecision::Continue, Some(current_set_size), 0)
    } else {
        let new_streak = streak + 1;
        if new_streak >= stuck_threshold {
            // stuck: surface a visible escalation and reset the streak to 0 (so
            // it re-escalates only after another `stuck_threshold` no-progress
            // observations, not on every subsequent Stop).
            (StopDecision::EscalateStuck, Some(current_set_size), 0)
        } else {
            (StopDecision::Continue, Some(current_set_size), new_streak)
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SessionState {
    pub phase: Phase,
    /// Pending-set size observed at the previous condukt Stop (`None` until the
    /// first observation). Drives progress detection for the condukt branch.
    #[serde(default)]
    pub condukt_prev_pending: Option<u32>,
    /// Consecutive no-progress observations for the condukt pending set.
    #[serde(default)]
    pub condukt_no_progress_streak: u32,
    /// Whether the Tier 2 delegation-record advisory has already fired this
    /// session (dedup — fires at most once). `#[serde(default)]` keeps older
    /// on-disk state files (without this field) deserializable.
    #[serde(default)]
    pub delegation_audit_warned: bool,
}

fn state_path(state_dir: &Path, session_id: &str) -> PathBuf {
    // `session_id` originates from hook input; sanitise it so it stays a single
    // component under `state_dir` and cannot traverse out via `../`.
    state_dir.join(format!(
        "{}.json",
        harness_core::store::safe_session(session_id)
    ))
}

pub fn load(state_dir: &Path, session_id: &str) -> SessionState {
    harness_core::store::load_json(&state_path(state_dir, session_id))
}

pub fn save(state_dir: &Path, session_id: &str, s: &SessionState) {
    harness_core::store::save_json(&state_path(state_dir, session_id), s);
}
