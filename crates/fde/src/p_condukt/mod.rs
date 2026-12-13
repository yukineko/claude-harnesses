//! P-condukt: the third predicate of `fde stop-gate` (stage 3 piece 5,
//! docs/DESIGN-fde-stage3-flow-integration.md D-1 / D-5), ported from
//! `autoflow stop` (`crates/autoflow/src/main.rs::stop_run`) with its semantics
//! unchanged. The modules `state`, `config`, `lock`, `condukt`, `backlog` and
//! `insights` are copies of autoflow's (the autoflow crate is not a
//! dependency); the on-disk contract is autoflow's (D-5): `~/.autoflow/state/
//! <session>.json`, `~/.autoflow/config.toml`, `~/.autoflow/state/log.jsonl`,
//! `AUTOFLOW_DISABLE`, `~/.condukt/state/<project_key>/run-*.json`,
//! `~/.session-insights/state/<session>.json`, `HARNESS_AUTONOMOUS`.
//!
//! Piece 6 (A5) is ported in [`delegation_audit`]: in the continuation phase,
//! after the live-driver stand-down and before the pending-run check, a
//! `/flow`-driven session whose condukt run finished without a
//! `fugu-router record` blocks once (`delegation_audit_warned` is persisted in
//! the shared `~/.autoflow/state/<session>.json`, D-5). It does not look at
//! `stop_hook_active` (as autoflow). The block is returned to
//! [`crate::stop_gate`], which combines it with the P-report / P-driver
//! blocks (never hiding or hidden by them).
//!
//! Not ported here: PreCompact and UserPromptSubmit (piece 7).
//!
//! Repeat-ledger waiver (operator ruling 2026-09-18, P5-W 2026-12-14): the
//! `Block`s this module returns are subject to autoflow's waiver, applied by
//! [`crate::stop_gate::combine_condukt_with`] (not here): when P-condukt is the
//! ONLY blocking contributor (no P-report / P-driver block), the second
//! identical block reason in a session (ledger gate key `"autoflow"`,
//! `harness_core::repeat::must_yield`) is let through as a visible
//! `systemMessage` instead. A P-condukt block combined with a P-report or
//! P-driver block is never waived, and neither of those is (flow had no
//! repeat waiver).
//!
//! Verdicts ([`Verdict`]):
//! * A8: `enabled = false` in the config, or `AUTOFLOW_DISABLE=1`: allow silently.
//! * A3: an explicit user stop in the transcript: allow silently (no state change).
//! * no session id, or an undeterminable driver liveness / condukt run-state:
//!   A4, a block (`判定不能`) on the first stop of a chain; on re-entry
//!   (`stop_hook_active`) a visible `systemMessage` allow plus one
//!   `bounded_allow` line in `log.jsonl`.
//! * A2: another live driver of this project (`backlog lock status`): allow silently.
//! * A1: the condukt run of the project has pending (`pending`/`failed`/stale
//!   `running`) tasks: block, with progress-based continuation.
//!
//! Ordering (the one deliberate difference from autoflow): autoflow asks
//! `backlog lock status` before it reads its own state. Here the session state
//! is read first and `backlog` is consulted only when the session is in the
//! continuation phase (there is a condukt run to judge); an idle or latched
//! `done` session allows without spawning anything. Verdicts for those two
//! phases do not depend on the liveness answer, except that an undeterminable
//! liveness answer is no longer reported for them (nothing is being judged).

mod backlog;
mod condukt;
mod config;
mod delegation_audit;
mod insights;
mod lock;
mod state;

use std::path::Path;

use harness_core::verdict::Determination;

use config::Config;
use state::{Phase, StopDecision};

/// The notice of P-condukt's bounded allow (an undeterminable condukt state let
/// through on re-entry); `fde stop-gate` tags that allow as `unchecked`.
pub const BOUNDED_ALLOW_MSG: &str = "autoflow: 判定不能のまま通しました";

/// What P-condukt decided, as a pure value.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to say: disabled, explicit stop, stand-down, idle/done, or no pending work.
    AllowSilent,
    /// Allow, but say why (a bounded allow of an undeterminable observation).
    Allow(String),
    /// Block (work remains, or an observation could not be made).
    Block(String),
}

/// The stop context P-condukt needs.
pub struct Input<'a> {
    /// The payload's `session_id` (falls back to `CLAUDE_CODE_SESSION_ID`).
    pub session: Option<&'a str>,
    /// The payload's `cwd` (falls back to the process cwd).
    pub cwd: Option<&'a str>,
    pub stop_hook_active: bool,
    /// An explicit user stop in the transcript (A3).
    pub user_stop: bool,
    /// The payload's `transcript_path` (the delegation audit, A5, reads it).
    pub transcript_path: Option<&'a str>,
}

/// Judge this stop for the condukt predicate (autoflow's `stop_run`).
pub fn evaluate(input: &Input) -> Outcome {
    // Operator escapes first (panic-free, before anything that can fail).
    let cfg = Config::load();
    if !cfg.enabled || Config::disabled_env() {
        return Outcome::AllowSilent;
    }
    let cwd = match input.cwd {
        Some(c) if !c.is_empty() => std::path::PathBuf::from(c),
        _ => std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
    };
    // A3: an observation of the user's instruction, so it is checked before the
    // undetermined blocks below. Not latched into `Phase::Done`.
    if input.user_stop {
        return Outcome::AllowSilent;
    }
    let session_id = crate::p_driver::session_of(input.session).unwrap_or_default();
    if session_id.is_empty() {
        return block_undetermined_bounded(
            &cfg.state_dir,
            &cwd,
            "",
            "session-id-undetermined",
            "session id が無いため autoflow の状態を判定できません",
            "hook payload に session_id が無く、CLAUDE_CODE_SESSION_ID も未設定です",
            input.stop_hook_active,
        );
    }

    let mut s = state::load(&cfg.state_dir, &session_id);
    let mut dirty = false;
    // The `/session-insights:record` demand was discarded (2026-12-08 user
    // ruling); an Idle session with enough activity goes straight to the
    // continuation checks. A low-activity Idle session allows.
    if s.phase == Phase::Idle {
        let metrics = insights::load_metrics(&session_id);
        if metrics.turns >= cfg.min_turns && metrics.tool_events >= cfg.min_tool_events {
            s.phase = Phase::Continuing;
            dirty = true;
        }
    }
    match s.phase {
        Phase::Idle | Phase::Done => return Outcome::AllowSilent,
        // `RecordRequested` is only read from state files written by older
        // versions; it is handled exactly like `Continuing`.
        Phase::RecordRequested | Phase::Continuing => {}
    }

    // A2: stand down while another live session is driving THIS project's
    // queue. Only a POSITIVE observation stands down silently; an answer that
    // could not be obtained is surfaced (A4).
    match lock::backlog_driver_active(&cwd) {
        Determination::Known(true) => return Outcome::AllowSilent,
        Determination::Known(false) => {}
        Determination::Undetermined(why) => {
            return block_undetermined_bounded(
                &cfg.state_dir,
                &cwd,
                &session_id,
                "driver-liveness-undetermined",
                "backlog の driver 稼働状況を判定できませんでした",
                why.as_str(),
                input.stop_hook_active,
            );
        }
    }
    if dirty {
        state::save(&cfg.state_dir, &session_id, &s);
    }

    // A5 (Tier 2 delegation-record advisory): independent of the pending-run
    // check below, fires at most once per session (deduped via the persisted
    // `delegation_audit_warned`) and regardless of `stop_hook_active`.
    if !s.delegation_audit_warned
        && delegation_audit::missing_delegation_record(
            input.transcript_path.unwrap_or_default(),
            &cwd,
        )
    {
        s.delegation_audit_warned = true;
        state::save(&cfg.state_dir, &session_id, &s);
        return block(
            &cwd,
            &session_id,
            "delegation-audit-missing",
            "/flow経由のcondukt実行が完了しましたが、fugu-router recordでのdelegation記録が見当たりません。\
`fugu-router record --class flow-delegation --delegation <fork|inline> ...`の呼び出しを確認してください。"
                .to_owned(),
        );
    }

    let pending = match condukt::find_pending(&cwd) {
        Determination::Known(pending) => pending,
        // An unread run-state must not end in `Phase::Done`; block and leave the
        // phase untouched so the next Stop re-observes.
        Determination::Undetermined(why) => {
            // Bounded like the other A4 sites (D-1 / A4): autoflow blocked here
            // unconditionally; a permanently unreadable run-state would then
            // block forever, so the re-entry is a visible, logged allow.
            return block_undetermined_bounded(
                &cfg.state_dir,
                &cwd,
                &session_id,
                "condukt-state-undetermined",
                "condukt の run-state を読み取れませんでした",
                why.as_str(),
                input.stop_hook_active,
            );
        }
    };
    if pending.is_empty() {
        // The condukt run has no pending task: the one legitimate stop. Allow
        // and latch (the backlog queue is not part of this machine).
        s.phase = Phase::Done;
        state::save(&cfg.state_dir, &session_id, &s);
        return Outcome::AllowSilent;
    }

    // Progress-based continuation: continue as long as the pending set is
    // shrinking; escalate (visibly) only on a stalled-progress streak.
    let (decision, next_prev, next_streak) = state::decide_progress(
        pending.len() as u32,
        s.condukt_prev_pending,
        s.condukt_no_progress_streak,
        cfg.stuck_threshold,
    );
    s.condukt_prev_pending = next_prev;
    s.condukt_no_progress_streak = next_streak;
    s.phase = Phase::Continuing;
    state::save(&cfg.state_dir, &session_id, &s);

    // Mark tasks as running so interruptions can be told from a live worker.
    // Not on the escalating Stop: re-asserting `running` there contradicts the
    // escalation and launders a task a worker already `failed`.
    if !matches!(decision, StopDecision::EscalateStuck) {
        let ids: Vec<&str> = pending.iter().map(|t| t.id.as_str()).collect();
        condukt::mark_running(&cwd, &ids);
    }

    let list = pending
        .iter()
        .map(|t| format!("- {} ({})", t.id, t.status))
        .collect::<Vec<_>>()
        .join("\n");
    match decision {
        // `DoneEmpty` cannot occur with a non-empty set; it continues defensively.
        StopDecision::Continue | StopDecision::DoneEmpty => block(
            &cwd,
            &session_id,
            "condukt-pending",
            format!(
                "condukt に残課題が {} 件あります:\n{}\n\n/condukt で続きを処理してください。",
                pending.len(),
                list
            ),
        ),
        StopDecision::EscalateStuck => {
            // Stalled progress: never silent. Autonomous keeps going, otherwise
            // the user is asked to confirm or redirect.
            let reason = if is_autonomous(&cwd) {
                format!(
                    "自律継続中: condukt の pending が {} 回連続で減っていません（進捗停滞を検知）。残課題 {} 件:\n{}\n\nout-of-band で対処しつつ継続します（/condukt を再実行）。",
                    cfg.stuck_threshold,
                    pending.len(),
                    list
                )
            } else {
                format!(
                    "進捗が止まっています: condukt の pending が {} 回連続で減っていません。残課題 {} 件:\n{}\n\n継続するか方針を変えるかユーザーに確認してください。",
                    cfg.stuck_threshold,
                    pending.len(),
                    list
                )
            };
            block(&cwd, &session_id, "condukt-pending-stuck", reason)
        }
    }
}

/// Whether the current run is autonomous, read DIRECTLY from the shared switch
/// (`harness_core::autonomy`): the env (`HARNESS_AUTONOMOUS`,
/// `CONDUKT_AUTONOMOUS`) beats the switch file, which defaults to off.
fn is_autonomous(cwd: &Path) -> bool {
    let resolved = harness_core::autonomy::resolve(cwd, None);
    if let Some(warning) = resolved.warning {
        eprintln!("{warning}");
    }
    resolved.autonomous
}

fn block(cwd: &Path, session: &str, check_kind: &str, reason: String) -> Outcome {
    emit_violation(cwd, session, check_kind);
    Outcome::Block(reason)
}

/// Block because an observation P-condukt needs could not be made. The caller
/// does NOT persist a phase: the answer is about this tick only.
fn block_undetermined(
    cwd: &Path,
    session: &str,
    check_kind: &str,
    what: &str,
    why: &str,
) -> Outcome {
    emit_violation(cwd, session, check_kind);
    Outcome::Block(format!(
        "{what}（判定不能）: {why}\n\n\
         これは「残作業が無い」という観測ではありません。原因を確認して解消してください\
         （恒久的に解消できない場合の緊急退避は AUTOFLOW_DISABLE=1）。"
    ))
}

/// [`block_undetermined`], bounded by `stop_hook_active`: on re-entry the stop
/// is allowed, never silently: one short `systemMessage` line, and the full
/// reason as a `bounded_allow` line in `<state_dir>/log.jsonl`.
fn block_undetermined_bounded(
    state_dir: &Path,
    cwd: &Path,
    session: &str,
    check_kind: &str,
    what: &str,
    why: &str,
    stop_hook_active: bool,
) -> Outcome {
    if stop_hook_active {
        harness_core::gate::run::append_jsonl(
            state_dir,
            &serde_json::json!({
                "event": "bounded_allow",
                "session_id": session,
                "what": what,
                "why": why,
            }),
        );
        return Outcome::Allow(BOUNDED_ALLOW_MSG.to_owned());
    }
    block_undetermined(cwd, session, check_kind, what, why)
}

/// Record a fleet-level violation for a blocking Stop (`overwatch::violation`).
/// Fail-soft: never changes the decision, never panics if the store is unwritable.
fn emit_violation(cwd: &Path, session: &str, check_kind: &str) {
    let raw = overwatch::violation::RawViolation {
        check_kind: Some(check_kind),
        ..Default::default()
    };
    let event = overwatch::violation::build_event(
        overwatch::violation::ViolationSource::Autoflow,
        &raw,
        session.to_string(),
        session.to_string(),
        overwatch::store::now(),
        None,
    );
    if let Some(event) = event {
        let _ = overwatch::store::append_violation(cwd, &event);
    }
}
