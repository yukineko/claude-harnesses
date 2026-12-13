//! Stop hook: read the transcript, compute cost, check against limits.
//!
//! A budget violation emits `{"decision":"block","reason":"…"}` so Claude
//! receives the overage notice and can wind down gracefully. A warn-only
//! crossing emits `{"systemMessage":"…"}` (advisory, shown to the user, not
//! the model; no block).
//!
//! **Something that could not be determined is not a spend of $0.** Every input
//! this gate needs can fail to be measured, and each failure resolves to the
//! restricted side rather than to `Allow`:
//!
//! * this session's cost (the sibling `subagents/` transcript dir exists but
//!   cannot be enumerated, so sub-agent spend is missing by an unknown amount),
//!   via [`undetermined_verdict`];
//! * the config that says which limits are armed, via
//!   [`config_undetermined_result`];
//! * the day total, when the ledger lock could not be acquired and the
//!   read-modify-write would therefore be unserialized, or when `ledger.json`
//!   is present but does not parse, via [`day_undetermined_verdict`].
//!
//! Only two paths still exit 0 silently, and both are KNOWN answers rather than
//! give-ups: a transcript that was read and holds nothing to price, and a
//! config that is genuinely absent (see `config::Config::load_checked`). A
//! transcript that could not be read (missing, a directory, unopenable) is not
//! "nothing to price"; it is an undetermined session cost.
//!
//! Alongside the budget verdict this gate also carries a cache-hit health
//! ([`crate::cache`]). It is advisory — a cold cache costs money but violates no
//! limit the operator set — so a degraded rate is promoted to `Warn` only when
//! the budget verdict is otherwise `Allow`. Every state, including "the check
//! did not run", is printed on the operator line, because a cache state that
//! renders as nothing is read as a pass.

use harness_core::estimate_transcript_cost;
use harness_core::pricing;
use harness_core::session::{self, SessionRecord};
use harness_core::verdict::Determination;
use serde_json::json;

use crate::config::Config;
use harness_core::ledger::Ledger;

pub struct GateResult {
    /// `None` when this session's cost could not be determined — printed as
    /// `unknown`, never as a number the gate did not measure.
    pub session_usd: Option<f64>,
    /// `None` when the day total is unmeasured: this session's cost is unknown,
    /// the ledger lock could not be taken, or `ledger.json` is corrupt (the
    /// ledger is deliberately left untouched in every one of those cases).
    pub day_usd: Option<f64>,
    pub verdict: Verdict,
    /// Cache-hit health for this session. `None` means the check did not RUN
    /// (no gauge record yet, or the cost path gave up before reaching it) — it
    /// is never "the cache is fine". `emit_and_exit` prints a line for `None`
    /// too, so a state that was not evaluated cannot be mistaken for a pass by
    /// its absence from the log.
    pub cache: Option<crate::cache::CacheHealth>,
}

pub enum Verdict {
    Allow,
    Warn(String),
    /// `(reason, check_kind)` — `check_kind` is a stable short discriminator
    /// (e.g. "session-budget-exceeded") for cross-gate correlated-error
    /// detection (`overwatch::violation::RawViolation::check_kind`),
    /// distinct from the human-readable `reason` so callers don't need to
    /// parse the (localized) message to tell which limit tripped.
    Block(String, &'static str),
}

/// Run the budget gate. Returns a GateResult (or None on data errors).
pub fn evaluate(
    cfg: &Config,
    session_id: &str,
    transcript_path: &str,
    today: &str,
) -> Option<GateResult> {
    evaluate_with_store(
        cfg,
        session_id,
        transcript_path,
        today,
        &session::default_state_dir(),
    )
}

/// `evaluate` with gauge's store injected (same seam, and same reason, as
/// `session_cost`'s `gauge_state_dir`): the ledger-lock cases need a scratch
/// store. `evaluate` always passes the real default.
fn evaluate_with_store(
    cfg: &Config,
    session_id: &str,
    transcript_path: &str,
    today: &str,
    gauge_state_dir: &std::path::Path,
) -> Option<GateResult> {
    // Cost source: prefer gauge's persisted canonical SessionRecord (avoids a
    // full transcript re-parse on every Stop) — but ONLY when it's fresh enough
    // to cover the current turn. budgetguard is a budget GATE, not a passive
    // recorder: gauge's record can lag by one turn if this Stop hook runs
    // before gauge's, and under-counting the current turn would let a turn
    // slip over budget. So a stale/missing/empty record falls back to the
    // accurate, timely `estimate_transcript_cost` (the pre-existing behavior).
    let session_usd = match session_cost(cfg, gauge_state_dir, session_id, transcript_path) {
        // Cost measured. (`Known(None)` = the transcript was read and holds
        // nothing to price; an unreadable transcript is `Undetermined`.)
        Determination::Known(Some(usd)) => usd,
        Determination::Known(None) => return None,
        Determination::Undetermined(why) => {
            // This session's spend could not be measured. Do NOT write an
            // under-counted number into the day ledger (that would bake the
            // under-count into every later day total), and do NOT fall through
            // to `verdict()`, which would read the missing spend as headroom.
            eprintln!("budgetguard: session cost undetermined: {why}");
            return Some(GateResult {
                session_usd: None,
                day_usd: None,
                verdict: undetermined_verdict(cfg, why.as_str()),
                // The cost path gave up before the cache check ran. `None` is
                // "not evaluated", printed as such -- not a silent pass.
                cache: None,
            });
        }
    };

    // Update the daily ledger with this session's latest cumulative cost
    // (`Ledger::record` stores today's increment over the session's earlier
    // days, so a session crossing midnight is not double-counted). Serialize the
    // whole load → record → save against other concurrent sessions so a
    // simultaneous Stop can't clobber our entry (lost update).
    let _guard = crate::lock::LedgerLock::acquire(&cfg.state_dir);
    if !_guard.held() {
        // We could not serialize against other sessions. Performing the
        // read-modify-write anyway is exactly the lost update `lock.rs`
        // describes, and its result — an under-counted day total — reads as
        // headroom. Decline the write and report the day as unmeasured.
        drop(_guard);
        return Some(GateResult {
            session_usd: Some(session_usd),
            day_usd: None,
            cache: cache_health(cfg, gauge_state_dir, session_id),
            verdict: day_undetermined_verdict(
                cfg,
                session_usd,
                "ledger lock is held by another session",
            ),
        });
    }
    let day_usd = match Ledger::load_checked(&cfg.state_dir) {
        Ok(mut ledger) => {
            let day_usd = ledger.record(session_id, today, session_usd);
            if let Err(e) = ledger.save(&cfg.state_dir) {
                // This Stop's day total was read and advanced in memory, so the
                // verdict below is on a measured number. What failed is the
                // persistence: other sessions will read a day total that lacks
                // this session's spend until a later save succeeds. That is an
                // under-count downstream, so it is reported, never swallowed.
                eprintln!(
                    "budgetguard: failed to save ledger.json in {} ({e}); this session's                      spend is NOT recorded for other sessions' day totals",
                    cfg.state_dir.display()
                );
            }
            day_usd
        }
        Err(load_err) => {
            // The on-disk ledger is unparseable or unreadable. Do NOT overwrite it (that would
            // erase the day's accumulated spend and fail the budget open), and
            // do NOT substitute this session's own cost for the day total: every
            // other session's spend is then missing by an unknown amount, and
            // `verdict()` would read that under-count as headroom. The day total
            // is unmeasured, which is exactly `day_undetermined_verdict`.
            drop(_guard);
            eprintln!(
                "budgetguard: {load_err}; preserving it untouched; day total is undetermined"
            );
            let reason = format!("{load_err} (preserved untouched)");
            return Some(GateResult {
                session_usd: Some(session_usd),
                day_usd: None,
                cache: cache_health(cfg, gauge_state_dir, session_id),
                verdict: day_undetermined_verdict(cfg, session_usd, &reason),
            });
        }
    };
    drop(_guard);

    let verdict = verdict(cfg, session_usd, day_usd);
    Some(GateResult {
        session_usd: Some(session_usd),
        day_usd: Some(day_usd),
        verdict,
        cache: cache_health(cfg, gauge_state_dir, session_id),
    })
}

/// Judge this session's cache-hit health from gauge's persisted record.
///
/// Returns `None` when there is no record to read — "the check did not run",
/// which the emit path prints explicitly. Note the deliberate asymmetry with
/// `session_cost`: freshness does not matter here. A hit RATE is a ratio, so a
/// record that lags one turn still answers the question correctly, whereas an
/// under-counted cost would let a turn slip over budget.
fn cache_health(
    cfg: &Config,
    gauge_state_dir: &std::path::Path,
    session_id: &str,
) -> Option<crate::cache::CacheHealth> {
    let rec = session::load_one(gauge_state_dir, session_id)?;
    Some(crate::cache::assess(
        &rec.models,
        cfg.cache_hit_min_rate,
        cfg.cache_hit_min_tokens,
    ))
}

/// The verdict when this session's spend IS known but the day total is not.
///
/// The two halves are independent, so the known half is still enforced exactly:
/// a session already over its own block limit reports that precise reason. Only
/// the day half degrades, and it degrades restrictively — but only if a daily
/// limit is actually armed. With no daily limit configured there is no
/// threshold an unknown day total could hide a crossing of, so it gates
/// nothing and the session verdict stands.
fn day_undetermined_verdict(cfg: &Config, session_usd: f64, why: &str) -> Verdict {
    // The session half is exactly measured — enforce it first so the operator
    // gets the specific reason rather than a generic "could not determine".
    if cfg.session_block_usd > 0.0 && session_usd >= cfg.session_block_usd {
        return verdict(cfg, session_usd, 0.0);
    }
    let msg = format!(
        "budgetguard: 本日の合計支出を測定できませんでした（{why}）。\n\
         未計測の支出は $0 ではありません。作業を保存し、コミットして終了してください。"
    );
    if cfg.daily_block_usd > 0.0 {
        Verdict::Block(msg, "day-total-undetermined")
    } else if cfg.daily_warn_usd > 0.0 {
        Verdict::Warn(format!("⚠ {msg}"))
    } else {
        // No daily limit armed: the day total gates nothing. Fall through to
        // the session-only verdict (daily thresholds are 0.0 = disabled).
        verdict(cfg, session_usd, 0.0)
    }
}

/// The result for "a config file exists but could not be read or parsed".
///
/// This deliberately does NOT route through `undetermined_verdict`. That
/// function decides Block vs Warn vs Allow by reading the configured limits —
/// the very thing that is unknown here. Handing it a `Config::default()` would
/// see every limit at 0.0, take the "the gate is switched off" branch, and
/// return `Allow` for precisely the input that motivated this split (measured:
/// a `budgetguard.toml` with `block_usd = 1.0` and one syntax error yielded
/// `verdict(999.0, 999.0) == Allow`). An unreadable config is not a disabled
/// gate; it is a gate that cannot tell whether it is disabled.
pub fn config_undetermined_result(why: &str) -> GateResult {
    GateResult {
        session_usd: None,
        day_usd: None,
        // No readable config means no threshold, so there is nothing to judge
        // the rate against. Reported as "not evaluated", never as healthy.
        cache: None,
        verdict: Verdict::Block(
            format!(
                "budgetguard: 設定を読み取れませんでした（{why}）。\n\
                 どの上限が設定されているか判定できないため、上限なしとは扱えません。\n\
                 設定ファイルを修正するか、BUDGETGUARD_DISABLE=1 で明示的に無効化してください。"
            ),
            "config-undetermined",
        ),
    }
}

/// The verdict for "this session's spend could not be measured".
///
/// The invariant is that an undetermined spend must never be treated as
/// headroom, so this never returns `Allow` while any limit is armed:
///
/// * a **block** limit configured (`> 0.0`) → `Block`. An unmeasured spend
///   could be over it, and the whole point of a block limit is that the turn
///   does not continue past it on an assumption.
/// * otherwise a **warn** limit configured → `Warn`. The operator asked to be
///   told about spend, so they are told that spend is unknown.
/// * every limit `0.0` → `Allow`. `Config::load_checked` never hands an
///   enabled gate an all-zero config (unset limits are derived from the ledger
///   or defaulted, user ruling 2026-10-19), so this arm is reached only by a
///   `Config` built directly, e.g. in unit tests.
pub fn undetermined_verdict(cfg: &Config, why: &str) -> Verdict {
    let msg = format!(
        "budgetguard: このセッションの費用を測定できませんでした（{why}）。\n\
         未計測の支出は $0 ではありません。作業を保存し、コミットして終了してください。"
    );
    if cfg.session_block_usd > 0.0 || cfg.daily_block_usd > 0.0 {
        Verdict::Block(msg, "cost-undetermined")
    } else if cfg.session_warn_usd > 0.0 || cfg.daily_warn_usd > 0.0 {
        Verdict::Warn(format!("⚠ {msg}"))
    } else {
        Verdict::Allow
    }
}

/// Resolve this session's USD cost. Prefers gauge's persisted canonical
/// `SessionRecord` (looked up under `gauge_state_dir` — gauge's own store, NOT
/// `cfg.state_dir`, which is budgetguard's ledger dir) when it is fresh enough
/// to cover the current turn (see [`record_is_fresh`]); otherwise falls back
/// to a full transcript re-parse via [`estimate_transcript_cost`].
///
/// Three answers, not two:
///
/// * `Known(Some(usd))` — the cost was measured.
/// * `Known(None)` — there is nothing to price: the transcript is a readable
///   regular file that holds no turns, and there is no usable record. The
///   caller allows the stop, because no spend was observed *and none was
///   missed*.
/// * `Undetermined(why)` — a spend source could not be read (including the
///   transcript itself: missing, a directory, or unopenable), or a model with
///   usage has no known rate (backlog ff98fed0: an unrecognized model id is
///   not $0), so any number here would be an under-count (see
///   [`TranscriptCostEstimate::complete_cost`], [`pricing::rate_for`]). The
///   caller must not price this as `0`.
///
/// `gauge_state_dir` is a parameter (rather than calling
/// `session::default_state_dir()` directly) so tests can point it at a
/// tempdir instead of the real `~/.gauge/store`; `evaluate` always passes the
/// real default.
fn session_cost(
    cfg: &Config,
    gauge_state_dir: &std::path::Path,
    session_id: &str,
    transcript_path: &str,
) -> Determination<Option<f64>> {
    if let Some(rec) = session::load_one(gauge_state_dir, session_id) {
        if !rec.models.is_empty() && record_is_fresh(&rec, transcript_path) {
            // An unpriceable model in the record is `Undetermined` (backlog
            // ff98fed0) and forwarded as such — never read as $0.
            return pricing::session_cost(rec.models.iter(), &cfg.price_overrides).map(Some);
        }
    }
    match estimate_transcript_cost(transcript_path, &cfg.price_overrides) {
        // `estimate_transcript_cost` returns `None` both for a transcript that
        // was read and holds nothing to price (a KNOWN zero) and for one that
        // could not be read at all (missing path, a directory, unreadable). The
        // second is not "no spend": the spend source was never observed, so it
        // is `Undetermined` (backlog 5a4cd3ff).
        None => match transcript_readable(transcript_path) {
            Ok(()) => Determination::Known(None),
            Err(why) => Determination::undetermined(why),
        },
        // `complete_cost` refuses to hand over a cost whose sub-agent spend was
        // not readable — exactly the under-count this gate must not allow.
        Some(est) => est.complete_cost().map(Some),
    }
}

/// `Ok(())` when `transcript_path` names a regular file this process can open
/// for reading; otherwise the reason it cannot be read. Used to tell "read,
/// nothing to price" apart from "never read".
fn transcript_readable(transcript_path: &str) -> Result<(), String> {
    let meta = std::fs::metadata(transcript_path)
        .map_err(|e| format!("transcript {transcript_path:?} cannot be read: {e}"))?;
    if !meta.is_file() {
        return Err(format!(
            "transcript {transcript_path:?} is not a regular file"
        ));
    }
    std::fs::File::open(transcript_path)
        .map(|_| ())
        .map_err(|e| format!("transcript {transcript_path:?} cannot be opened: {e}"))
}

/// A gauge record "covers the current turn" when it was written at/after the
/// transcript file's last modification — i.e. gauge's Stop hook already ran
/// (and persisted) for this same turn. If the record predates the transcript's
/// mtime (or either timestamp is unavailable/unparseable), treat it as stale:
/// the record may lag by one turn behind an in-flight write, and a budget gate
/// must never under-count the current turn.
fn record_is_fresh(rec: &SessionRecord, transcript_path: &str) -> bool {
    let Some(mtime) = std::fs::metadata(transcript_path)
        .ok()
        .and_then(|m| m.modified().ok())
    else {
        return false;
    };
    let Some(updated_at) = chrono::DateTime::parse_from_rfc3339(&rec.updated_at).ok() else {
        return false;
    };
    let updated_at: std::time::SystemTime = updated_at.into();
    updated_at >= mtime
}

/// Deterministic "budget pressure" signal for downstream cost-aware routing
/// (consumed by `fugu-router` via `budgetguard status --json`). True once the
/// day's spend has reached the daily warn threshold — the same point at which
/// the gate starts warning. A non-positive threshold means "unset" → no
/// pressure (parity with the gate, which treats `0.0` limits as disabled).
pub fn budget_pressure(day_usd: f64, daily_warn_usd: f64) -> bool {
    daily_warn_usd > 0.0 && day_usd >= daily_warn_usd
}

fn verdict(cfg: &Config, session_usd: f64, day_usd: f64) -> Verdict {
    // Check block limits first (higher priority than warn).
    if cfg.session_block_usd > 0.0 && session_usd >= cfg.session_block_usd {
        return Verdict::Block(
            format!(
                "budgetguard: セッション予算超過 ${:.4} / ${:.2} (上限)。\n\
             作業を保存し、コミットして終了してください。",
                session_usd, cfg.session_block_usd
            ),
            "session-budget-exceeded",
        );
    }
    if cfg.daily_block_usd > 0.0 && day_usd >= cfg.daily_block_usd {
        return Verdict::Block(
            format!(
                "budgetguard: 日次予算超過 ${:.4} / ${:.2} (上限)。\n\
             作業を保存し、コミットして終了してください。",
                day_usd, cfg.daily_block_usd
            ),
            "daily-budget-exceeded",
        );
    }

    // Warn limits.
    let mut warns = Vec::new();
    if cfg.session_warn_usd > 0.0 && session_usd >= cfg.session_warn_usd {
        warns.push(format!(
            "セッション費用 ${:.4} が警告閾値 ${:.2} を超えています",
            session_usd, cfg.session_warn_usd
        ));
    }
    if cfg.daily_warn_usd > 0.0 && day_usd >= cfg.daily_warn_usd {
        warns.push(format!(
            "本日累計 ${:.4} が警告閾値 ${:.2} を超えています",
            day_usd, cfg.daily_warn_usd
        ));
    }

    if warns.is_empty() {
        Verdict::Allow
    } else {
        Verdict::Warn(format!("⚠ budgetguard:\n{}", warns.join("\n")))
    }
}

/// The `check_kind` of a blocking result, for cross-gate correlated-error
/// detection — `None` for `Allow`/`Warn`/no-result, so the caller only emits
/// a violation on an actual block.
pub fn block_check_kind(result: &Option<GateResult>) -> Option<&'static str> {
    match result {
        Some(GateResult {
            verdict: Verdict::Block(_, check_kind),
            ..
        }) => Some(*check_kind),
        _ => None,
    }
}

/// Emit the Stop hook output and exit.
pub fn emit_and_exit(result: Option<GateResult>) -> ! {
    match result {
        None => {
            // The transcript was read and holds nothing to price: a known
            // zero, so the stop is allowed. (An unreadable transcript never
            // reaches here; `session_cost` reports it as `Undetermined`.)
            harness_core::gate::run::exit_allow();
        }
        Some(r) => {
            // Running totals to stderr (operator-visible log; never touches the
            // stdout JSON the hook protocol parses). An unmeasured total prints
            // as `unknown`, never as `$0.0000` — the operator must be able to
            // tell "spent nothing" from "could not tell".
            fn usd(v: Option<f64>) -> String {
                match v {
                    Some(v) => format!("${v:.4}"),
                    None => "unknown".to_string(),
                }
            }
            eprintln!(
                "budgetguard: session {} / day {}",
                usd(r.session_usd),
                usd(r.day_usd)
            );
            // Always printed, every state, including "did not run". A cache
            // state that renders as nothing would be read as "fine" — the same
            // silence-is-a-pass defect this check exists to remove.
            eprintln!(
                "budgetguard: {}",
                match &r.cache {
                    Some(h) => h.describe(),
                    None => "cache not evaluated (no gauge record for this session)".to_string(),
                }
            );
            // A degraded hit rate is advisory, not a block: it costs money, it
            // does not violate a limit the operator set. But it must reach the
            // user, so it is promoted to the same `systemMessage` channel a
            // budget warning uses when nothing louder is already being said. A
            // Warn or Block already speaks; appending would bury both.
            let verdict = match (r.verdict, &r.cache) {
                (Verdict::Allow, Some(h)) if h.is_degraded() => {
                    Verdict::Warn(format!("budgetguard: {}", h.describe()))
                }
                (v, _) => v,
            };
            match verdict {
                Verdict::Allow => harness_core::gate::run::exit_allow(),
                Verdict::Warn(msg) => {
                    println!("{}", json!({ "systemMessage": msg }));
                    harness_core::gate::run::exit_allow();
                }
                Verdict::Block(reason, _check_kind) => {
                    // Repeat ledger: operator ruling 2026-09-18.
                    harness_core::repeat::emit_stop_block("budgetguard", &reason);
                    std::process::exit(0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn budget_pressure_tracks_warn_threshold() {
        // Below warn => no pressure; at/over warn => pressure.
        assert!(!budget_pressure(4.0, 5.0));
        assert!(budget_pressure(5.0, 5.0));
        assert!(budget_pressure(9.0, 5.0));
        // Unset (non-positive) threshold => never pressure, matching the gate.
        assert!(!budget_pressure(100.0, 0.0));
    }

    /// Resolve a `session_cost` result that must be `Known` (the fixtures below
    /// all have a readable transcript and no sub-agent dir). Panics rather than
    /// substituting `0.0` if it came back `Undetermined`, so a regression that
    /// makes these paths undeterminable fails loudly instead of asserting over
    /// a fabricated cost.
    fn known_cost(d: Determination<Option<f64>>) -> Option<f64> {
        match d {
            Determination::Known(v) => v,
            // `unreachable!` rather than `panic!`, because this crate denies
            // `clippy::panic` (see main.rs). It still fails the test loudly and
            // prints the reason — it never substitutes a fabricated cost.
            Determination::Undetermined(why) => {
                unreachable!("cost must be Known here, got Undetermined({why:?})")
            }
        }
    }

    fn cfg(sw: f64, sb: f64, dw: f64, db: f64) -> Config {
        Config {
            session_warn_usd: sw,
            session_block_usd: sb,
            daily_warn_usd: dw,
            daily_block_usd: db,
            ..Config::default()
        }
    }

    #[test]
    fn allow_below_all_thresholds() {
        let c = cfg(1.0, 2.0, 5.0, 10.0);
        assert!(matches!(verdict(&c, 0.5, 0.5), Verdict::Allow));
    }

    #[test]
    fn warn_is_inclusive_at_threshold() {
        let c = cfg(1.0, 2.0, 5.0, 10.0);
        // session cost exactly at the warn threshold (>=) warns but doesn't block.
        assert!(matches!(verdict(&c, 1.0, 1.0), Verdict::Warn(_)));
    }

    #[test]
    fn block_is_inclusive_at_threshold_and_beats_warn() {
        let c = cfg(1.0, 2.0, 5.0, 10.0);
        // session cost exactly at the block threshold blocks (>=), not just warns.
        assert!(matches!(verdict(&c, 2.0, 2.0), Verdict::Block(_, _)));
    }

    #[test]
    fn daily_block_triggers_independently_of_session() {
        let c = cfg(0.0, 0.0, 0.0, 10.0); // only a daily block configured
        assert!(matches!(verdict(&c, 0.01, 10.0), Verdict::Block(_, _)));
        assert!(matches!(verdict(&c, 0.01, 9.99), Verdict::Allow));
    }

    #[test]
    fn zero_threshold_means_disabled() {
        let c = cfg(0.0, 0.0, 0.0, 0.0);
        // `verdict` itself reads a 0 limit as "that axis is off". A loaded
        // config never reaches it with EVERY limit 0 while enabled: unset
        // limits are derived or defaulted in `Config::load_checked` (see
        // config.rs `an_absent_config_with_no_history_gets_the_default_limits`).
        // Even a large cost is allowed when every limit is 0 (disabled).
        assert!(matches!(verdict(&c, 999.0, 999.0), Verdict::Allow));
    }

    // --- gauge SessionRecord source + freshness guard -----------------------

    use harness_core::usage::ModelUsage;
    use std::collections::BTreeMap;

    /// Write a one-model transcript (opus, 1M in + 1M out => $30.00 USD) to a
    /// temp file and return its path. Every test below shares this fixture so
    /// the "same cost" assertions have a single ground truth.
    fn write_transcript(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "budgetguard-gate-{}-{name}.jsonl",
            std::process::id()
        ));
        let body = concat!(
            r#"{"type":"assistant","timestamp":"2026-06-22T10:00:01Z","message":{"model":"claude-opus-4-8","content":[{"type":"text","text":"x"}],"usage":{"input_tokens":1000000,"output_tokens":1000000,"cache_read_input_tokens":0}}}"#,
            "\n",
        );
        std::fs::write(&p, body).unwrap();
        p
    }

    fn opus_models(input: u64, output: u64) -> BTreeMap<String, ModelUsage> {
        let mut m = BTreeMap::new();
        m.insert(
            "claude-opus-4-8".to_string(),
            ModelUsage {
                input,
                output,
                cache_write_5m: 0,
                cache_write_1h: 0,
                cache_read: 0,
            },
        );
        m
    }

    fn sample_record(updated_at: &str) -> SessionRecord {
        SessionRecord {
            session_id: "sess-fresh".to_string(),
            project: "harness".to_string(),
            cwd: "/cwd".to_string(),
            models: opus_models(1_000_000, 1_000_000),
            turns: 1,
            tools: BTreeMap::new(),
            first_ts: None,
            last_ts: None,
            agents: BTreeMap::new(),
            updated_at: updated_at.to_string(),
        }
    }

    /// (a) A fresh record (updated_at at/after the transcript's mtime) yields
    /// the SAME cost `estimate_transcript_cost` would compute from the raw
    /// transcript — the whole point of preferring the canon is that it must
    /// not change the number.
    #[cfg(unix)]
    #[test]
    fn fresh_record_matches_transcript_parse_cost() {
        let tp = write_transcript("fresh-match");
        let store = tempfile::tempdir().unwrap();

        // updated_at far in the future relative to the transcript's mtime =>
        // unambiguously fresh regardless of filesystem timestamp resolution.
        let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let rec = sample_record(&future);
        session::upsert(store.path(), &rec);

        let cfg = Config::default();
        let via_record = known_cost(session_cost(
            &cfg,
            store.path(),
            "sess-fresh",
            tp.to_str().unwrap(),
        ))
        .expect("fresh record path");
        let via_parse = estimate_transcript_cost(tp.to_str().unwrap(), &cfg.price_overrides)
            .expect("transcript parse")
            .complete_cost()
            .require()
            .expect("opus transcript is priced");
        assert!(
            (via_record - via_parse).abs() < 1e-9,
            "record={via_record} parse={via_parse}"
        );
        assert!((via_record - 30.0).abs() < 1e-9, "{via_record}");

        let _ = std::fs::remove_file(&tp);
    }

    /// (b) A stale record (updated_at BEFORE the transcript's mtime — i.e.
    /// gauge's write predates the current turn) must NOT be trusted; the gate
    /// falls back to the transcript parse instead of under-counting.
    #[cfg(unix)]
    #[test]
    fn stale_record_falls_back_to_transcript_parse() {
        let tp = write_transcript("stale-fallback");
        let store = tempfile::tempdir().unwrap();

        // updated_at far in the past relative to the transcript's mtime =>
        // unambiguously stale.
        let past = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let rec = sample_record(&past);
        session::upsert(store.path(), &rec);

        let cfg = Config::default();
        let cost = known_cost(session_cost(
            &cfg,
            store.path(),
            "sess-fresh",
            tp.to_str().unwrap(),
        ))
        .expect("fallback path");
        // Falls back to the transcript (same fixture => same $30.00), proving
        // the stale record's numbers were NOT used blindly (record_is_fresh
        // gated it out even though it happens to carry identical usage here).
        assert!((cost - 30.0).abs() < 1e-9, "{cost}");
        assert!(!record_is_fresh(&rec, tp.to_str().unwrap()));

        let _ = std::fs::remove_file(&tp);
    }

    /// (b, continued) Missing record (no gauge store / no record for this
    /// session id) also falls back cleanly.
    #[test]
    fn missing_record_falls_back_to_transcript_parse() {
        let tp = write_transcript("missing-fallback");
        let store = tempfile::tempdir().unwrap(); // empty — no record written

        let cfg = Config::default();
        let cost = known_cost(session_cost(
            &cfg,
            store.path(),
            "no-such-session",
            tp.to_str().unwrap(),
        ))
        .expect("fallback path");
        assert!((cost - 30.0).abs() < 1e-9, "{cost}");

        let _ = std::fs::remove_file(&tp);
    }

    /// An empty-models record (e.g. a legacy/degenerate record) is also
    /// treated as unusable and falls back, even if nominally "fresh".
    #[cfg(unix)]
    #[test]
    fn empty_models_record_falls_back_even_if_fresh() {
        let tp = write_transcript("empty-models");
        let store = tempfile::tempdir().unwrap();

        let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let mut rec = sample_record(&future);
        rec.models = BTreeMap::new();
        session::upsert(store.path(), &rec);

        let cfg = Config::default();
        let cost = known_cost(session_cost(
            &cfg,
            store.path(),
            "sess-fresh",
            tp.to_str().unwrap(),
        ))
        .expect("fallback path");
        assert!((cost - 30.0).abs() < 1e-9, "{cost}");

        let _ = std::fs::remove_file(&tp);
    }

    /// The fail-open this gate's own docstring warns about ("under-counting the
    /// current turn would let a turn slip over budget"), exercised end to end: a
    /// transcript whose sibling `subagents/` dir HAS a sub-agent transcript in
    /// it but cannot be enumerated must not be priced as if that spend were $0.
    ///
    /// Before the tri-state migration `subagent_files` returned an empty `Vec`
    /// here, so the sub-agent spend silently vanished and the gate compared a
    /// too-small number against the limits.
    #[cfg(unix)]
    #[test]
    fn unreadable_subagents_dir_is_undetermined_and_blocks_when_a_limit_is_armed() {
        use std::os::unix::fs::PermissionsExt;

        let base = tempfile::tempdir().unwrap();
        let stem = "sess-undet";
        let sub_dir = base.path().join(stem).join("subagents");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let tp = base.path().join(format!("{stem}.jsonl"));
        // Main transcript: a cheap turn well under any limit.
        std::fs::write(
            &tp,
            concat!(
                r#"{"type":"assistant","timestamp":"2026-06-22T10:00:01Z","message":{"model":"claude-opus-4-8","content":[],"usage":{"input_tokens":10,"output_tokens":10}}}"#,
                "\n",
            ),
        )
        .unwrap();
        // A real, expensive sub-agent whose spend is about to become unreadable.
        std::fs::write(
            sub_dir.join("agent-aaa.jsonl"),
            concat!(
                r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-opus-4-8","content":[],"usage":{"input_tokens":1000000,"output_tokens":1000000}}}"#,
                "\n",
            ),
        )
        .unwrap();

        let store = tempfile::tempdir().unwrap(); // no gauge record → transcript path
        let cfg = Config {
            session_block_usd: 10.0,
            ..Config::default()
        };
        let tp_str = tp.to_str().unwrap();

        // Readable: the sub-agent spend IS counted, and it alone blows the limit.
        let readable = known_cost(session_cost(&cfg, store.path(), "sess-undet", tp_str))
            .expect("readable cost");
        assert!(
            readable > 10.0,
            "fixture must exceed the block limit while readable: {readable}"
        );

        std::fs::set_permissions(&sub_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            std::fs::read_dir(&sub_dir).is_err(),
            "precondition: subagents dir must be unreadable as this user (root?)"
        );

        let got = session_cost(&cfg, store.path(), "sess-undet", tp_str);
        // Restore before asserting, so a red assertion never leaves the dir
        // locked for the TempDir cleanup.
        let _ = std::fs::set_permissions(&sub_dir, std::fs::Permissions::from_mode(0o755));
        let why = match got {
            Determination::Undetermined(why) => why,
            // `unreachable!` rather than `panic!` (crate denies clippy::panic).
            Determination::Known(v) => {
                unreachable!("an unreadable sub-agent spend must be Undetermined, priced as {v:?}")
            }
        };

        // …and the gate resolves that to the restricted side, not Allow.
        assert!(
            matches!(
                undetermined_verdict(&cfg, why.as_str()),
                Verdict::Block(_, _)
            ),
            "an armed block limit must block on an unmeasurable spend"
        );
        // Warn-only config: still not Allow.
        let warn_cfg = Config {
            session_warn_usd: 1.0,
            ..Config::default()
        };
        assert!(matches!(
            undetermined_verdict(&warn_cfg, why.as_str()),
            Verdict::Warn(_)
        ));
        // Every limit disabled → the gate is off; `verdict` allows ANY cost in
        // that config, so there is no threshold an under-count could hide.
        assert!(matches!(
            undetermined_verdict(&Config::default(), why.as_str()),
            Verdict::Allow
        ));
        assert!(matches!(
            verdict(&Config::default(), 999.0, 999.0),
            Verdict::Allow
        ));
    }

    /// Set up the $30 fixture session and return `(cfg, transcript, store)`.
    /// Shared by the ledger-lock cases below so the contended and uncontended
    /// runs differ ONLY in whether the lock is held.
    #[cfg(unix)]
    fn lock_fixture(
        name: &str,
        cfg_fields: Config,
    ) -> (Config, std::path::PathBuf, tempfile::TempDir) {
        let tp = write_transcript(name);
        let store = tempfile::tempdir().unwrap();
        let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let mut rec = sample_record(&future);
        rec.session_id = name.to_string();
        session::upsert(store.path(), &rec);
        (cfg_fields, tp, store)
    }

    /// The gate-level half of the cache watch: the verdict site must actually
    /// carry the health, not just be able to compute it. Fixture is a record
    /// whose whole input is uncached.
    #[cfg(unix)]
    #[test]
    fn a_collapsed_cache_rate_reaches_the_gate_result_and_warns() {
        let ledger_dir = tempfile::tempdir().unwrap();
        let (cfg, tp, store) = lock_fixture(
            "cache-cold",
            Config {
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        // `sample_record` is 1M input / 0 cache_read = a 0% hit rate.
        let r = evaluate_with_store(
            &cfg,
            "cache-cold",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(
            r.cache.as_ref().is_some_and(|h| h.is_degraded()),
            "the gate result must carry the degraded health, got {:?}",
            r.cache
        );
        let _ = std::fs::remove_file(&tp);
    }

    /// ANTI-VACUITY CONTROL for the test above: the same fixture with a cached
    /// record must NOT be degraded. Without this, "it reported degraded" is
    /// consistent with a check that reports degraded unconditionally.
    #[cfg(unix)]
    #[test]
    fn a_warm_cache_rate_reaches_the_gate_result_and_does_not_warn() {
        let ledger_dir = tempfile::tempdir().unwrap();
        let (cfg, tp, store) = lock_fixture(
            "cache-warm",
            Config {
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        // Overwrite the fixture record with a warm one: 1k fresh input against
        // 1M cached reads.
        let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let mut rec = sample_record(&future);
        rec.session_id = "cache-warm".to_string();
        let mut warm = opus_models(1_000, 1_000_000);
        for u in warm.values_mut() {
            u.cache_read = 1_000_000;
        }
        rec.models = warm;
        session::upsert(store.path(), &rec);

        let r = evaluate_with_store(
            &cfg,
            "cache-warm",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(
            matches!(r.cache, Some(crate::cache::CacheHealth::Healthy { .. })),
            "a warm session must read as healthy, got {:?}",
            r.cache
        );
        assert!(matches!(r.verdict, Verdict::Allow));
        let _ = std::fs::remove_file(&tp);
    }

    /// An unreadable config must block even though a `Config::default()` has
    /// every limit at 0.0 — and this test pins the TRAP that makes a dedicated
    /// path necessary: `undetermined_verdict` handed the same default would
    /// take its "the gate is switched off" branch and return `Allow`. If that
    /// second assertion ever changes, the rationale written into
    /// `config_undetermined_result`'s doc comment has gone stale and must be
    /// rewritten rather than quietly diverging from the code.
    #[test]
    fn an_undetermined_config_blocks_despite_zero_default_limits() {
        let r = config_undetermined_result("budgetguard.toml could not be parsed");
        assert!(
            matches!(r.verdict, Verdict::Block(_, "config-undetermined")),
            "an unreadable config is not a disabled gate"
        );
        assert_eq!(r.session_usd, None);
        assert_eq!(r.day_usd, None);
        assert!(
            matches!(
                undetermined_verdict(&Config::default(), "x"),
                Verdict::Allow
            ),
            "the trap this path exists to avoid must still be real"
        );
    }

    /// ANTI-VACUITY CONTROL for the contention cases below: with the lock free,
    /// this exact fixture measures the day total and allows. Any Block observed
    /// in the contended twin is therefore caused by the contention.
    #[cfg(unix)]
    #[test]
    fn an_uncontended_ledger_lock_measures_the_day_and_allows() {
        let ledger_dir = tempfile::tempdir().unwrap();
        let (cfg, tp, store) = lock_fixture(
            "lock-free",
            Config {
                daily_block_usd: 100.0,
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        let r = evaluate_with_store(
            &cfg,
            "lock-free",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert_eq!(r.day_usd, Some(30.0), "the day total must be measured");
        assert!(matches!(r.verdict, Verdict::Allow));
        let _ = std::fs::remove_file(&tp);
    }

    /// A live lock means we cannot serialize the read-modify-write. The day
    /// total is then UNMEASURED, and an unmeasured total under an armed daily
    /// limit must not be reported as headroom.
    #[cfg(unix)]
    #[test]
    fn a_contended_ledger_lock_makes_the_day_undetermined_and_blocks() {
        let ledger_dir = tempfile::tempdir().unwrap();
        // Another session is inside the critical section: it holds the kernel
        // lock on `ledger.lock` for the whole evaluation.
        let _other_session = crate::lock::LedgerLock::acquire(ledger_dir.path());
        assert!(
            _other_session.held(),
            "fixture: the other session holds the lock"
        );
        let (cfg, tp, store) = lock_fixture(
            "lock-busy",
            Config {
                daily_block_usd: 100.0,
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        let r = evaluate_with_store(
            &cfg,
            "lock-busy",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert_eq!(r.day_usd, None, "an unserialized day total is not measured");
        assert!(
            matches!(r.verdict, Verdict::Block(_, "day-total-undetermined")),
            "an armed daily limit plus an unmeasured day total must block"
        );
        assert!(
            !ledger_dir.path().join("ledger.json").exists(),
            "the unserialized read-modify-write must be declined, not performed"
        );
        let _ = std::fs::remove_file(&tp);
    }

    /// Guards against overshooting: with NO daily limit armed there is no
    /// threshold an unknown day total could hide a crossing of, so it gates
    /// nothing. Without this the fix would block every contended Stop.
    #[cfg(unix)]
    #[test]
    fn a_contended_lock_with_no_daily_limit_armed_still_allows() {
        let ledger_dir = tempfile::tempdir().unwrap();
        // Another session holds the kernel lock for the whole evaluation.
        let _other_session = crate::lock::LedgerLock::acquire(ledger_dir.path());
        assert!(
            _other_session.held(),
            "fixture: the other session holds the lock"
        );
        let (cfg, tp, store) = lock_fixture(
            "lock-nolimit",
            Config {
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        let r = evaluate_with_store(
            &cfg,
            "lock-nolimit",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(matches!(r.verdict, Verdict::Allow));
        let _ = std::fs::remove_file(&tp);
    }

    /// The session half is measured independently of the ledger, so a session
    /// already over ITS limit reports that precise reason rather than
    /// degrading into the generic day-undetermined message.
    #[cfg(unix)]
    #[test]
    fn a_contended_lock_still_reports_a_session_block_precisely() {
        let ledger_dir = tempfile::tempdir().unwrap();
        // Another session holds the kernel lock for the whole evaluation.
        let _other_session = crate::lock::LedgerLock::acquire(ledger_dir.path());
        assert!(
            _other_session.held(),
            "fixture: the other session holds the lock"
        );
        let (cfg, tp, store) = lock_fixture(
            "lock-sess",
            Config {
                session_block_usd: 10.0,
                daily_block_usd: 100.0,
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        let r = evaluate_with_store(
            &cfg,
            "lock-sess",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(
            matches!(r.verdict, Verdict::Block(_, "session-budget-exceeded")),
            "the exactly-known session overage must keep its specific reason"
        );
        let _ = std::fs::remove_file(&tp);
    }

    /// (c) Enforcement (verdict + day ledger) is unchanged by the cost source:
    /// `evaluate` still blocks/warns/allows purely off the resulting
    /// `session_usd`/`day_usd` numbers, regardless of whether they came from
    /// the record or the transcript. This exercises the full `evaluate` path
    /// (ledger update included) with a fresh record supplying the cost.
    #[cfg(unix)]
    #[test]
    fn evaluate_enforcement_unaffected_by_record_source() {
        let tp = write_transcript("enforcement");
        let store = tempfile::tempdir().unwrap();
        let ledger_dir = tempfile::tempdir().unwrap();

        let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let mut rec = sample_record(&future);
        rec.session_id = "sess-enforce".to_string();
        session::upsert(store.path(), &rec);

        // session_block_usd well below the $30.00 fixture cost => must block,
        // exactly as it would if the cost had come from a transcript parse.
        let cfg = Config {
            session_block_usd: 10.0,
            state_dir: ledger_dir.path().to_path_buf(),
            ..Config::default()
        };

        let session_usd = known_cost(session_cost(
            &cfg,
            store.path(),
            "sess-enforce",
            tp.to_str().unwrap(),
        ))
        .expect("cost");
        assert!((session_usd - 30.0).abs() < 1e-9);
        assert!(matches!(
            verdict(&cfg, session_usd, session_usd),
            Verdict::Block(_, _)
        ));

        let _ = std::fs::remove_file(&tp);
    }

    /// 207d0da6: a corrupt ledger.json makes the day total UNMEASURED. With an
    /// armed daily limit that must resolve to the day-undetermined Block, not
    /// fall back to this session's spend and run the normal `verdict()` (which
    /// reads $30 < $100 as headroom).
    #[cfg(unix)]
    #[test]
    fn a_corrupt_ledger_makes_the_day_undetermined_and_blocks() {
        let ledger_dir = tempfile::tempdir().unwrap();
        let garbage = b"{ this is not json";
        std::fs::write(ledger_dir.path().join("ledger.json"), garbage).unwrap();
        let (cfg, tp, store) = lock_fixture(
            "ledger-corrupt",
            Config {
                daily_block_usd: 100.0,
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        let r = evaluate_with_store(
            &cfg,
            "ledger-corrupt",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(
            matches!(r.verdict, Verdict::Block(_, "day-total-undetermined")),
            "an armed daily limit plus a corrupt ledger must block"
        );
        assert_eq!(
            std::fs::read(ledger_dir.path().join("ledger.json")).unwrap(),
            garbage,
            "the corrupt ledger must be preserved byte-for-byte"
        );
        let _ = std::fs::remove_file(&tp);
    }

    /// Overshoot guard for the test above: with NO daily limit armed a corrupt
    /// ledger gates nothing and the session verdict stands (Allow here).
    #[cfg(unix)]
    #[test]
    fn a_corrupt_ledger_with_no_daily_limit_armed_still_allows() {
        let ledger_dir = tempfile::tempdir().unwrap();
        std::fs::write(ledger_dir.path().join("ledger.json"), b"{ not json").unwrap();
        let (cfg, tp, store) = lock_fixture(
            "ledger-corrupt-nolimit",
            Config {
                state_dir: ledger_dir.path().to_path_buf(),
                ..Config::default()
            },
        );
        let r = evaluate_with_store(
            &cfg,
            "ledger-corrupt-nolimit",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(matches!(r.verdict, Verdict::Allow));
        let _ = std::fs::remove_file(&tp);
    }

    // --- backlog ff98fed0 (consumer erasure): the gauge-record cost source ---

    /// backlog ff98fed0 (consumer erasure). A FRESH gauge `SessionRecord` whose
    /// only model (`claude-newfamily-1`) has usage but no known rate must make
    /// `session_cost` Undetermined, and with an armed $1 session block the gate
    /// must block as `cost-undetermined` — the record path must not erase the
    /// Undetermined into `Known(Some(0.0))`. The transcript is the $30 opus
    /// fixture, so a fall-through to the transcript parse would also be caught
    /// (it would yield a Known $30 / `session-budget-exceeded`).
    ///
    /// What this does NOT prove: it does not exercise the transcript-parse path
    /// (covered by tests/backlog_ff98fed0.rs), a record mixing priced and
    /// unpriced models, the daily ledger, or the warn-only branch of
    /// `undetermined_verdict`.
    #[cfg(unix)]
    #[test]
    fn fresh_gauge_record_with_unpriced_model_is_undetermined_and_blocks() {
        let tp = write_transcript("ff98fed0-record-unpriced");
        let store = tempfile::tempdir().unwrap();
        let ledger_dir = tempfile::tempdir().unwrap();
        let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let mut rec = sample_record(&future);
        rec.session_id = "ff98fed0-record-unpriced".to_string();
        let mut models = BTreeMap::new();
        models.insert(
            "claude-newfamily-1".to_string(),
            ModelUsage {
                input: 1_000_000,
                output: 0,
                cache_write_5m: 0,
                cache_write_1h: 0,
                cache_read: 0,
            },
        );
        rec.models = models;
        session::upsert(store.path(), &rec);
        assert!(
            record_is_fresh(&rec, tp.to_str().unwrap()),
            "apparatus: the record must be fresh so the record path is the one taken"
        );

        let cfg = Config {
            session_block_usd: 1.0,
            state_dir: ledger_dir.path().to_path_buf(),
            ..Config::default()
        };
        let got = session_cost(
            &cfg,
            store.path(),
            "ff98fed0-record-unpriced",
            tp.to_str().unwrap(),
        );
        assert!(
            matches!(got, Determination::Undetermined(_)),
            "backlog ff98fed0: fresh gauge record with unpriced model must be Undetermined, got {got:?}"
        );

        let r = evaluate_with_store(
            &cfg,
            "ff98fed0-record-unpriced",
            tp.to_str().unwrap(),
            "2026-07-31",
            store.path(),
        )
        .expect("result");
        assert!(
            matches!(r.verdict, Verdict::Block(_, "cost-undetermined")),
            "backlog ff98fed0: expected Block(cost-undetermined), got {}",
            match &r.verdict {
                Verdict::Allow => "Allow".to_string(),
                Verdict::Warn(m) => format!("Warn({m})"),
                Verdict::Block(m, k) => format!("Block({m}, {k})"),
            }
        );
        assert_eq!(
            r.session_usd, None,
            "an undetermined cost must not be a number"
        );
        let _ = std::fs::remove_file(&tp);
    }
}
