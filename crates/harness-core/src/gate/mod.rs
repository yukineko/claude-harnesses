//! Shared Stop-gate infrastructure for the completion gates (donegate,
//! reviewgate, tdd).
//!
//! These three plugins each ship a Stop hook that runs project commands as
//! subprocesses, counts consecutive blocks per session, and consumes a one-shot
//! skip marker. The dangerous bits — spawning a subprocess with a timeout and a
//! bounded-tail log, persisting per-session attempt state, and the
//! never-break-a-turn panic guard — were duplicated verbatim across all three.
//! Centralizing them here keeps the risky subprocess code in exactly one place
//! while each plugin keeps its own config keys, messages, skip-marker filename
//! and log fields in a thin adapter.
//!
//! * [`runner`] — bounded-tail subprocess runner (`run`).
//! * [`state`] — per-session attempt counter (`load`/`save`/`reset`/`bump`).
//! * [`run`] — the panic guard (`run_guarded`) and skip-marker consumer
//!   (`consume_skip`).
//!
//! Separately from that Stop-gate plumbing, [`protection`] holds the
//! fleet-wide [`Protection`] statement type every blocking gate (not only the
//! Stop gates — see [`crate::fleet::BLOCKING_GATES`]) uses to declare what it
//! protects, from what, and on what grounds.

pub mod protection;
pub mod run;
pub mod runner;
pub mod state;

pub use protection::Protection;

/// The sentence a blocking PreToolUse gate appends to a deny / ask reason
/// (docs/specs/gate-block-to-issue.md C1). Wording only: it carries no verdict.
pub fn issue_hint() -> &'static str {
    "対処できなければ `backlog add --untestable \"<理由>\"`（または再現テスト付き）で課題にして、次の処理へ進む。"
}
