//! `fde stop-gate`: the Stop hook (docs/DESIGN-fde-stage3-flow-integration.md,
//! piece 1, decisions D-1 / D-2).
//!
//! The hook reads the Stop payload on stdin. For every registered target whose
//! `owner.json` names the payload's `session_id`, completion is computed with
//! the very function `fde report` uses ([`crate::evidence::report`]); this
//! module never re-derives it.
//!
//! | outcome | stdout | exit |
//! |---|---|---|
//! | no owned target, or every owned target reports `Clean` | empty | 0 |
//! | an owned target is determined not done | `{"decision":"block","reason":...}` naming the root, the incomplete requirement ids and `fde report` | 0 |
//! | an owned target is determined not done, nothing is undetermined, and the payload's `background_tasks` is an array with >= 1 element (fde-t14 R1) | `{"systemMessage":...}` advisory (no `decision`) naming the root, "not done" and the task count; one line per root (unfinished targets plus the owned worktree, same path once) is appended to `<state dir>/stop-advisory.jsonl` once, after the final output is known and only if it is not a block; if that append fails the stop blocks as above | 0 |
//! | the `cwd` repo's `.backlog/wants.toml` has a live want (P-wants, `p_wants.rs`) | block naming the wants; visible allow on an explicit user stop or a measured circuit trip; background tasks do not soften it | 0 |
//! | the session owns a branch (P-branch) not merged into main, no block applies, and `background_tasks` has >= 1 element (fde-stopgate-bg R1, ruling 2026-12-22 「動いている間は通知だけ」) | `{"systemMessage":...}` advisory (no `decision`) naming the branch and that a merge is still needed; P-driver and P-condukt blocks stay blocks and carry no advisory wording (R3) | 0 |
//! | undeterminable (enumeration / owner / registration / evidence unreadable, missing `session_id`, unparsable stdin) and `stop_hook_active` is false | `{"decision":"block","reason":...}` | 0 |
//! | undeterminable and `stop_hook_active` is true | `{"systemMessage":reason}` (bounded allow, never silent) | 0 |
//!
//! P-pending ([`crate::pending::apply_to_stop`], autonomy-enforce-1 R5) runs last:
//! an otherwise allowed stop with no background task and unresolved
//! `fde pending` items blocks, once per session per unresolved list
//! (`stop_hook_active` is not consulted).
//!
//! P-condukt repeat waiver (ruling 2026-09-18): a P-condukt block whose reason
//! was already blocked once in this session (repeat ledger key `"autoflow"`)
//! and which is the only blocking contributor is replaced by a
//! `{"systemMessage":...}` allow; see [`combine_condukt_with`]. P-report /
//! P-driver blocks, alone or combined with a P-condukt block, are not waived.
//!
//! A known-incomplete target blocks even on re-entry (it is a determined
//! fact, not a guess); only "cannot determine" is bounded by
//! `stop_hook_active`. A panic is fail-closed through
//! `harness_core::gate::run::run_guarded`. A stdout write failure exits 2
//! (block) rather than 0.
//!
//! Piece 4 (D-1 / D-5): a second predicate, P-driver (`crate::p_driver`, flow's
//! Stop gate moved here), is evaluated on every stop and combined with P-report
//! by [`combine`]: any block blocks; P-driver undeterminable is a visible
//! UNCHECKED allow that never hides a P-report block. An explicit user stop
//! turns a P-driver block into a visible allow (user 2026-12-20:
//! 「明示的にとめてもらわない限りとまらなくていい」; flow had no such exemption),
//! running background tasks do not.
//!
//! Pieces 2 and 3 (D-2): a human-only unratified target (or an unreadable
//! `target.toml`) and an explicit user stop in the transcript allow with a
//! `systemMessage` ([`Outcome::Notice`]); a delegated-ratify unratified target
//! is still "not done" like in `fde report`.

use std::io::{IsTerminal, Read, Write};
use std::path::Path;

use harness_core::verdict::{Determination, Verdict};
use serde_json::{json, Value};

use crate::p_branch;
use crate::p_condukt::{self, Outcome as Condukt};
use crate::p_driver::{self, decide::Outcome as Driver};
use crate::{delegate, evidence, owner, ratify, stop_intent, target};

/// What the hook decided, as a pure value (testable without a process).
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Allow silently.
    Allow,
    /// Allow, but say why on stdout as a `systemMessage` (never silent):
    /// waiting on a human ratification, an unreadable `target.toml`, or an
    /// explicit user stop.
    Notice(String),
    /// Allow because background tasks are running (fde-t14 R1, fde-stopgate-bg
    /// R1): a `systemMessage` like [`Outcome::Notice`], but its text is advisory
    /// wording that must never be mixed into a block reason (R3). The ledger row
    /// is written once, from the final output (R4), not here.
    Advisory(String),
    /// Block: a determined incomplete target.
    Block(String),
    /// Block unless `stop_hook_active`: could not determine.
    Undetermined(String),
}

/// The advisory ledger, relative to the state dir (fde-t14 R1).
pub const ADVISORY_LEDGER: &str = "stop-advisory.jsonl";

/// Append one JSON line per `roots` entry: session, root, background task
/// count, unix time. Any IO failure is returned (the caller blocks).
fn append_advisory(
    state_dir: &Path,
    session: &str,
    roots: &[String],
    background: usize,
) -> std::io::Result<()> {
    let ts = crate::ask::now_secs()
        .ok_or_else(|| std::io::Error::other("the system clock is before the unix epoch"))?;
    let mut buf = String::new();
    for root in roots {
        buf.push_str(
            &json!({
                "session": session,
                "root": root,
                "background_tasks": background,
                "ts_unix": ts,
            })
            .to_string(),
        );
        buf.push('\n');
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(state_dir.join(ADVISORY_LEDGER))?;
    f.write_all(buf.as_bytes())?;
    f.flush()
}

/// Add `path` (canonicalized when possible) to the ledger roots unless the same
/// path is already there (A1/A5: one row per path).
fn add_root(roots: &mut Vec<String>, path: &Path) {
    let canon = |s: &str| {
        std::fs::canonicalize(s)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| s.to_owned())
    };
    let want = canon(&path.display().to_string());
    if !roots.iter().any(|r| canon(r) == want) {
        roots.push(want);
    }
}

/// A `fde report` line summarising the advisory ledger for `root`
/// (count and last time). `None` when there is no advisory for it. An
/// unreadable ledger is said so, never shown as "no advisory".
pub fn advisory_report_line(state_dir: &Path, root: &Path) -> Option<String> {
    let text = match std::fs::read_to_string(state_dir.join(ADVISORY_LEDGER)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(format!("advisory ledger unreadable: {e}")),
    };
    let want = root.display().to_string();
    let mut n = 0usize;
    let mut last: Option<u64> = None;
    let mut bad = 0usize;
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(l) {
            Ok(v) if v.get("root").and_then(Value::as_str) == Some(want.as_str()) => {
                n += 1;
                last = last.max(v.get("ts_unix").and_then(Value::as_u64));
            }
            Ok(_) => {}
            Err(_) => bad += 1,
        }
    }
    if n == 0 && bad == 0 {
        return None;
    }
    let mut s = format!(
        "advisory stops while background tasks ran: {n} (last at unix time {})",
        last.map_or("unknown".to_owned(), |t| t.to_string())
    );
    if bad > 0 {
        s.push_str(&format!("; {bad} unparsable ledger line(s)"));
    }
    Some(s)
}

/// The lines of a report naming the incomplete requirement ids.
fn id_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| {
            l.starts_with("unresolved (")
                || l.starts_with("unmeasured (")
                || l.starts_with("not runnable here (")
        })
        .collect()
}

/// Judge the owned targets of `session` under `state_dir`.
///
/// `user_stop` is the explicit-stop signal read from the transcript (piece 3):
/// it turns blocks into a notice, but only for the stop itself.
///
/// `background` is the number of elements of the payload's `background_tasks`
/// array (fde-t14 R1); it is `0` when the key is absent, not an array, or an
/// empty array, all of which keep the historical block (restrictive).
///
/// The second element is the set of unfinished-target roots to record in the
/// advisory ledger when (and only when) the stop's final output is an advisory;
/// it is non-empty only for an [`Outcome::Advisory`].
pub fn evaluate(
    state_dir: &Path,
    session: Option<&str>,
    user_stop: bool,
    background: usize,
) -> (Outcome, Vec<String>) {
    let mut roots = Vec::new();
    let o = judge_targets(state_dir, session, user_stop, background, &mut roots);
    (o, roots)
}

fn judge_targets(
    state_dir: &Path,
    session: Option<&str>,
    user_stop: bool,
    background: usize,
    advisory_roots: &mut Vec<String>,
) -> Outcome {
    let session = match session {
        Some(s) if !s.trim().is_empty() => s,
        _ => {
            return Outcome::Undetermined(
                "the Stop payload has no usable session_id, so no owned target can be named"
                    .to_owned(),
            )
        }
    };
    let targets = match ratify::registered_targets(state_dir) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => {
            return Outcome::Undetermined(format!(
                "cannot enumerate the registered targets: {}",
                why.as_str()
            ))
        }
    };
    let mut blocks: Vec<String> = Vec::new();
    let mut block_roots: Vec<String> = Vec::new();
    let mut undetermined: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for t in &targets {
        match owner::read(state_dir, &t.state_key) {
            owner::Owner::Unowned => continue,
            owner::Owner::Corrupt(why) => {
                undetermined.push(format!(
                    "target {}: owner.json is unreadable ({why}), so its owner is unknown",
                    t.root.display()
                ));
                continue;
            }
            owner::Owner::Owned(rec) if rec.owner != session => continue,
            owner::Owner::Owned(_) => {}
        }
        // Piece 2: human-only ratification (or an unreadable target.toml,
        // which fde resolves to human-only) cannot be completed by this
        // session, so blocking would deadlock; say so instead.
        let cfg = delegate::read_config(state_dir, &t.state_key);
        let unreadable = match &cfg {
            delegate::ConfigRead::Undetermined(why) => Some(why.clone()),
            _ => None,
        };
        match ratify::status(t, state_dir) {
            Determination::Known(ratify::Status::Unratified { .. }) => {
                if let Some(why) = unreadable {
                    notes.push(format!(
                        "target {}: not ratified, and its target.toml is unreadable ({why}); \
                         fde treats that as human-only ratification, so this stop waits for a human",
                        t.root.display()
                    ));
                    continue;
                }
                if cfg == delegate::ConfigRead::Set(delegate::RatifyMode::Human) {
                    notes.push(format!(
                        "target {}: waits for a human ratification (ratify = \"human\"); \
                         this session cannot ratify it",
                        t.root.display()
                    ));
                    continue;
                }
            }
            Determination::Known(ratify::Status::Ratified { .. }) => {
                if let Some(why) = unreadable {
                    notes.push(format!(
                        "target {}: its target.toml is unreadable ({why}), so evidence cannot run \
                         and this session cannot make progress; a human must fix target.toml",
                        t.root.display()
                    ));
                    continue;
                }
            }
            Determination::Undetermined(_) => {}
        }
        match evidence::report(t, state_dir) {
            Determination::Known(rep) => match &rep.verdict {
                Verdict::Clean(_) => {}
                Verdict::Violation(why) => {
                    let mut msg =
                        format!("target {} is not done: {}", t.root.display(), why.as_str());
                    for l in id_lines(&rep.text) {
                        msg.push_str("\n  ");
                        msg.push_str(l);
                    }
                    // fde-t8 R3: the same `停滞:` line `fde report` shows.
                    if let Some(line) = crate::stall::display_line(t, state_dir) {
                        msg.push_str("\n  ");
                        msg.push_str(&line);
                    }
                    msg.push_str(&format!("\n  see: fde report {}", t.root.display()));
                    blocks.push(msg);
                    block_roots.push(t.root.display().to_string());
                }
                Verdict::Undetermined(u) => undetermined.push(format!(
                    "target {}: the completion verdict is undetermined: {}",
                    t.root.display(),
                    u.as_str()
                )),
            },
            Determination::Undetermined(why) => undetermined.push(format!(
                "target {}: cannot determine completion: {} (run `fde report {}`)",
                t.root.display(),
                why.as_str(),
                t.root.display()
            )),
        }
    }
    if user_stop && (!blocks.is_empty() || !undetermined.is_empty()) {
        let mut all = notes;
        all.extend(blocks);
        all.extend(undetermined);
        return Outcome::Notice(format!(
            "fde stop-gate: the user explicitly asked to stop, so this stop is allowed \
             although an owned target is not confirmed complete.\n{}",
            all.join("\n")
        ));
    }
    if !blocks.is_empty() && undetermined.is_empty() && background > 0 {
        // fde-t14 R1: background work is running, so this stop is only an
        // advisory. The ledger row is appended by `run`, once, after the final
        // output is known (fde-stopgate-bg R4): a later P-driver / P-branch /
        // P-condukt block must leave no row.
        let mut all = notes;
        all.extend(blocks);
        *advisory_roots = block_roots;
        return Outcome::Advisory(format!(
            "fde stop-gate: advisory only: {background} background task(s) are still running, \
             so this stop is allowed although an owned target is not done (未完了).\n{}",
            all.join("\n")
        ));
    }
    if !blocks.is_empty() {
        let mut all = blocks;
        all.extend(undetermined);
        return Outcome::Block(format!(
            "fde stop-gate: this session owns a target that is not complete.\n{}",
            all.join("\n")
        ));
    }
    if !undetermined.is_empty() {
        return Outcome::Undetermined(format!(
            "fde stop-gate: cannot determine completion of an owned target.\n{}",
            undetermined.join("\n")
        ));
    }
    if !notes.is_empty() {
        return Outcome::Notice(format!(
            "fde stop-gate: allowed this stop; an owned target needs a human.\n{}",
            notes.join("\n")
        ));
    }
    Outcome::Allow
}

/// The P-driver outcome after the stop's own context (user ruling 2026-12-20:
/// 「明示的にとめてもらわない限りとまらなくていい」): an explicit user stop in the
/// transcript (`user_stop`; the entry passes
/// [`stop_intent::driver_stop_in_force`], which keeps a stop until an explicit
/// resume) is the only way a P-driver `Block` becomes an allow,
/// and it is a visible one (a `systemMessage`). Running background tasks do NOT
/// soften a P-driver block (fde-t14 R1 `p_driver_block_beats_advisory`): the
/// session keeps working while they run. Every other outcome passes through
/// unchanged.
pub fn driver_with_stop_context(driver: Driver, user_stop: bool, background: usize) -> Driver {
    let _ = background;
    match driver {
        Driver::Block(r) if user_stop => Driver::Allow(format!(
            "fde stop-gate (P-driver): the user explicitly asked to stop, so this stop is \
             allowed although work remains:\n{r}"
        )),
        other => other,
    }
}

/// Combine P-report with P-driver (D-1: any predicate that blocks blocks;
/// each predicate keeps its own undeterminable handling).
///
/// * P-driver `Block` blocks regardless of P-report (and of running background
///   tasks); only an explicit user stop softens it, applied beforehand by
///   [`driver_with_stop_context`]. A P-report block or undetermined reason is
///   kept in the reason.
/// * P-driver undeterminable is an UNCHECKED allow message; it never hides a
///   P-report block and never turns a P-report block into an allow.
/// * P-driver allow messages (claimed elsewhere, circuit trip, empty queue,
///   explicit user stop) are appended as a `systemMessage` when
///   nothing blocks.
pub fn combine(report: Outcome, driver: Driver) -> Outcome {
    let (d_block, d_msg) = match driver {
        Driver::Block(r) => (Some(r), None),
        Driver::Allow(m) => (None, Some(m)),
        Driver::Undetermined(u) => (None, Some(p_driver::decide::unchecked_message(&u))),
        Driver::AllowSilent => (None, None),
    };
    if let Some(d) = d_block {
        return Outcome::Block(match report {
            Outcome::Block(r) => format!("{r}\n{d}"),
            Outcome::Undetermined(r) => {
                format!("{d}\nfde stop-gate (P-report) could not determine as well: {r}")
            }
            Outcome::Notice(n) => format!("{n}\n{d}"),
            // R3: advisory wording never appears in a block reason.
            Outcome::Advisory(_) | Outcome::Allow => d,
        });
    }
    let join = |base: String| match &d_msg {
        Some(m) => format!("{base}\n{m}"),
        None => base,
    };
    match report {
        Outcome::Block(r) => Outcome::Block(join(r)),
        Outcome::Undetermined(r) => Outcome::Undetermined(join(r)),
        Outcome::Notice(n) => Outcome::Notice(join(n)),
        Outcome::Advisory(n) => Outcome::Advisory(join(n)),
        Outcome::Allow => d_msg.map_or(Outcome::Allow, Outcome::Notice),
    }
}

/// Fold P-condukt into the P-report/P-driver outcome (D-1): its `Block` blocks
/// over everything (a P-report block or undetermined reason is kept in the
/// reason); its `Allow` message (a bounded allow of an undeterminable
/// observation, containing 判定不能) is appended and never hides a block; its
/// `AllowSilent` (disabled, explicit stop, stand-down, idle/done) changes nothing.
#[cfg(test)]
pub fn combine_condukt(prior: Outcome, condukt: Condukt) -> Outcome {
    combine_condukt_with(prior, condukt, |_| false)
}

/// The repeat-ledger gate name for the P-condukt waiver. It is deliberately
/// autoflow's own key, because P-condukt is the port of autoflow's Stop gate
/// and emits the same reason text: a finding autoflow's hook already blocked
/// in this session is the same finding, so fde yields on it too (and vice
/// versa) instead of blocking the one finding once per plugin.
const CONDUKT_REPEAT_GATE: &str = "autoflow";

/// The one-line, visible notice emitted instead of a waived P-condukt block
/// (same text shape as `harness_core::repeat`'s waiver notice).
fn condukt_waiver_notice(reason: &str) -> String {
    let headline = reason
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches("🔴 ").trim_start_matches("autoflow: "))
        .map(|l| {
            let mut s: String = l.chars().take(80).collect();
            if l.chars().count() > 80 {
                s.push('…');
            }
            s
        })
        .filter(|s| !s.is_empty());
    let base = format!("{CONDUKT_REPEAT_GATE}: 同じ指摘の2度目のため通しました（未解消）");
    match headline {
        Some(h) => format!("{base}— {h}"),
        None => base,
    }
}

/// [`combine_condukt`] with the repeat-ledger waiver (operator ruling
/// 2026-09-18 「全 gate で 2度目は無条件に通す」): when P-condukt is the ONLY
/// blocking contributor (the prior outcome is `Allow` or a `Notice`, i.e. no
/// P-report / P-driver block or undetermined) and `must_yield(reason)` says
/// this exact finding was already blocked in this session, the block becomes
/// a visible `Notice` (never silent). P-report / P-driver blocks are never
/// waived (flow had no repeat waiver), and a P-condukt block combined with
/// one of them stays a block.
pub fn combine_condukt_with(
    prior: Outcome,
    condukt: Condukt,
    must_yield: impl FnOnce(&str) -> bool,
) -> Outcome {
    match condukt {
        Condukt::AllowSilent => prior,
        Condukt::Block(c)
            if matches!(
                prior,
                Outcome::Allow | Outcome::Notice(_) | Outcome::Advisory(_)
            ) =>
        {
            if must_yield(&c) {
                let w = condukt_waiver_notice(&c);
                match prior {
                    Outcome::Notice(n) => Outcome::Notice(format!("{n}\n{w}")),
                    Outcome::Advisory(n) => Outcome::Advisory(format!("{n}\n{w}")),
                    _ => Outcome::Notice(w),
                }
            } else {
                Outcome::Block(match prior {
                    Outcome::Notice(n) => format!("{n}\n{c}"),
                    _ => c,
                })
            }
        }
        Condukt::Block(c) => Outcome::Block(match prior {
            Outcome::Block(r) => format!("{r}\n{c}"),
            Outcome::Undetermined(r) => {
                format!("{c}\nfde stop-gate (P-report/P-driver) could not determine as well: {r}")
            }
            Outcome::Notice(n) => format!("{n}\n{c}"),
            Outcome::Advisory(_) | Outcome::Allow => c,
        }),
        Condukt::Allow(m) => match prior {
            Outcome::Block(r) => Outcome::Block(format!("{r}\n{m}")),
            Outcome::Undetermined(r) => Outcome::Undetermined(format!("{r}\n{m}")),
            Outcome::Notice(n) => Outcome::Notice(format!("{n}\n{m}")),
            Outcome::Advisory(n) => Outcome::Advisory(format!("{n}\n{m}")),
            Outcome::Allow => Outcome::Notice(m),
        },
    }
}

/// The stdout JSON (and whether anything is printed) for `outcome`.
pub fn render(outcome: &Outcome, stop_hook_active: bool) -> Option<Value> {
    match outcome {
        Outcome::Allow => None,
        Outcome::Notice(m) | Outcome::Advisory(m) => Some(json!({"systemMessage": m})),
        Outcome::Block(r) => Some(json!({"decision": "block", "reason": r})),
        Outcome::Undetermined(r) if !stop_hook_active => {
            Some(json!({"decision": "block", "reason": r}))
        }
        Outcome::Undetermined(r) => Some(json!({
            "systemMessage": format!("fde stop-gate allowed this stop without a verdict (re-entry): {r}")
        })),
    }
}

pub(crate) fn read_raw() -> std::io::Result<String> {
    let cap = harness_core::hook::MAX_STDIN_BYTES;
    let mut buf = Vec::new();
    std::io::stdin().take(cap + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > cap {
        return Err(std::io::Error::other(format!(
            "the payload on stdin exceeds {cap} bytes"
        )));
    }
    String::from_utf8(buf).map_err(|e| std::io::Error::other(e.to_string()))
}

/// The Stop hook entry. Never returns.
pub fn run() -> ! {
    let interactive = std::io::stdin().is_terminal();
    let raw = harness_core::gate::run::read_stop_payload_guarded("fde", interactive, read_raw());
    let payload: Option<Value> = serde_json::from_str(&raw).ok();
    let active = payload
        .as_ref()
        .and_then(|v| v.get("stop_hook_active"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // fde-t14 R1: only a non-empty array counts; anything else is 0 (block).
    let background = payload
        .as_ref()
        .and_then(|v| v.get("background_tasks"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let session = payload
        .as_ref()
        .and_then(|v| v.get("session_id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    harness_core::gate::run::run_guarded("fde", interactive, active, move || {
        // Piece 3: a missing/unreadable transcript is "no stop intent"
        // (restrictive). Evaluated inside the guard so a panic is fail-closed.
        let user_stop = payload
            .as_ref()
            .and_then(|v| v.get("transcript_path"))
            .and_then(Value::as_str)
            .is_some_and(stop_intent::user_requested_stop);
        // P-driver only: the stop also stays in force across later unrelated
        // messages (spec fde-065b353f R1). Same restrictive default.
        let driver_stop = payload
            .as_ref()
            .and_then(|v| v.get("transcript_path"))
            .and_then(Value::as_str)
            .is_some_and(stop_intent::driver_stop_in_force);
        let mut ledger_dir: Option<std::path::PathBuf> = None;
        let mut ledger_roots: Vec<String> = Vec::new();
        let outcome = if payload.is_none() {
            Outcome::Undetermined("the Stop payload on stdin is not valid JSON".to_owned())
        } else {
            match target::state_dir() {
                Determination::Known(dir) => {
                    let (o, roots) = evaluate(&dir, session.as_deref(), user_stop, background);
                    ledger_roots = roots;
                    ledger_dir = Some(dir);
                    o
                }
                Determination::Undetermined(why) => Outcome::Undetermined(format!(
                    "cannot resolve the fde state directory: {}",
                    why.as_str()
                )),
            }
        };
        // Piece 4: P-driver runs on every stop (also when P-report could not be
        // evaluated), and the two are combined (D-1).
        let driver = p_driver::evaluate(p_driver::session_of(session.as_deref()).as_deref());
        let driver = driver_with_stop_context(driver, driver_stop, background);
        let driver_unchecked = matches!(driver, Driver::Undetermined(_));
        let outcome = combine(outcome, driver);
        // P-branch (2026-12-15 "stop only at the goal"): a session that owns a
        // committed branch not merged into main has not reached its goal.
        // Pending session-master queue items are deliberately not consulted.
        // fde-stopgate-bg R1: with background tasks running, the determined
        // "unmerged" arm is an advisory. It is folded in after every block
        // predicate (below) so a block never carries its wording (R3).
        let (branch, branch_worktree) =
            p_branch::evaluate(session.as_deref(), user_stop, active, background);
        let (branch_advisory, branch) = match (branch, branch_worktree) {
            (Condukt::Allow(m), Some(wt)) => (Some((m, wt)), Condukt::AllowSilent),
            (other, _) => (None, other),
        };
        let branch_spoke = branch_advisory.is_some() || branch != Condukt::AllowSilent;
        let outcome = combine_condukt_with(outcome, branch, |_| false);
        // Piece 5: P-condukt (autoflow's Stop gate) is the third predicate.
        let condukt = p_condukt::evaluate(&p_condukt::Input {
            session: session.as_deref(),
            cwd: payload
                .as_ref()
                .and_then(|v| v.get("cwd"))
                .and_then(Value::as_str),
            stop_hook_active: active,
            user_stop,
            transcript_path: payload
                .as_ref()
                .and_then(|v| v.get("transcript_path"))
                .and_then(Value::as_str),
        });
        let condukt_bounded =
            matches!(&condukt, Condukt::Allow(m) if m == p_condukt::BOUNDED_ALLOW_MSG);
        let waived = std::cell::Cell::new(false);
        let outcome = combine_condukt_with(outcome, condukt, |reason| {
            let y = harness_core::repeat::must_yield(CONDUKT_REPEAT_GATE, reason);
            waived.set(y);
            y
        });
        let outcome = match branch_advisory {
            Some((m, wt)) => match outcome {
                // A block (or an undetermined first stop) wins: no advisory
                // wording, no ledger row for the worktree.
                Outcome::Block(_) | Outcome::Undetermined(_) => outcome,
                Outcome::Allow => {
                    add_root(&mut ledger_roots, &wt);
                    Outcome::Advisory(m)
                }
                Outcome::Notice(n) => {
                    add_root(&mut ledger_roots, &wt);
                    Outcome::Notice(format!("{n}\n{m}"))
                }
                Outcome::Advisory(n) => {
                    add_root(&mut ledger_roots, &wt);
                    Outcome::Advisory(format!("{n}\n{m}"))
                }
            },
            None => outcome,
        };
        // wants-order R5: P-wants, after the branch advisory (a live want is a
        // block even while that advisory applies) and before the ledger.
        let outcome = crate::p_wants::fold(
            outcome,
            crate::p_wants::evaluate(
                payload
                    .as_ref()
                    .and_then(|v| v.get("cwd"))
                    .and_then(Value::as_str),
                session.as_deref(),
                user_stop,
            ),
        );
        // gate-block-to-issue C2 / C3: the unfiled-deny predicate, folded in
        // before the ledger so a block it raises writes no advisory row.
        let outcome = if payload.is_none() {
            outcome
        } else {
            let transcript = payload
                .as_ref()
                .and_then(|v| v.get("transcript_path"))
                .and_then(Value::as_str);
            crate::stop_deny::fold(outcome, transcript, active)
        };
        // R4: the ledger is appended once, from the FINAL output, only when it
        // is not a block. A failed append is a failure to record: block.
        let outcome = match (&outcome, ledger_dir.as_deref(), session.as_deref()) {
            (Outcome::Advisory(_) | Outcome::Notice(_), Some(dir), Some(sid))
                if !ledger_roots.is_empty() =>
            {
                match append_advisory(dir, sid, &ledger_roots, background) {
                    Ok(()) => outcome,
                    Err(why) => Outcome::Block(format!(
                        "fde stop-gate: the advisory could not be recorded in {ADVISORY_LEDGER} \
                         ({why}), so the block stands"
                    )),
                }
            }
            (Outcome::Advisory(_) | Outcome::Notice(_), _, _) if !ledger_roots.is_empty() => {
                Outcome::Block(format!(
                    "fde stop-gate: the advisory could not be recorded in {ADVISORY_LEDGER} \
                     (no state directory or session id), so the block stands"
                ))
            }
            _ => outcome,
        };
        // P-pending (autonomy-enforce-1 R5), lowest priority: only when the
        // other predicates allow, and none of P-driver / P-branch was left
        // unchecked or had something to say.
        let outcome = if driver_unchecked || branch_spoke {
            outcome
        } else {
            crate::pending::apply_to_stop(
                outcome,
                session.as_deref(),
                background,
                user_stop,
                payload
                    .as_ref()
                    .and_then(|v| v.get("cwd"))
                    .and_then(Value::as_str)
                    .map(std::path::Path::new),
            )
        };
        let rendered = render(&outcome, active);
        let blocks = rendered
            .as_ref()
            .and_then(|v| v.get("decision"))
            .and_then(Value::as_str)
            == Some("block");
        // DoD-C3 R2: this body exits itself, so run_guarded never records the
        // verdict. Record a block before printing it; an allow (nothing printed,
        // or only a systemMessage) is recorded by exit_allow.
        if blocks {
            harness_core::usage_log::record_gate_verdict_or_warn(
                harness_core::usage_log::Outcome::Block,
                None,
            );
        }
        if let Some(v) = rendered {
            let mut out = std::io::stdout();
            if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
                eprintln!("fde stop-gate: cannot write the decision to stdout");
                std::process::exit(2);
            }
        }
        if blocks {
            std::process::exit(0)
        }
        if matches!(outcome, Outcome::Undetermined(_)) {
            // An undetermined outcome let through on re-entry is not a clean
            // allow: tag it the way run_guarded tags its own re-entry allow.
            harness_core::usage_log::record_gate_verdict_or_warn(
                harness_core::usage_log::Outcome::Allow,
                Some("reentry-undetermined"),
            );
            std::process::exit(0)
        }
        // Other allows that are not clean carry a rule token too (precedence:
        // reentry-undetermined above, then unchecked, then repeat-waiver).
        let rule = if driver_unchecked || condukt_bounded {
            Some("unchecked")
        } else if waived.get() {
            Some("repeat-waiver")
        } else {
            None
        };
        if let Some(rule) = rule {
            harness_core::usage_log::record_gate_verdict_or_warn(
                harness_core::usage_log::Outcome::Allow,
                Some(rule),
            );
            std::process::exit(0)
        }
        harness_core::gate::run::exit_allow()
    })
}

#[cfg(test)]
mod combine_tests {
    use super::*;

    #[test]
    fn driver_block_blocks_over_every_report_outcome() {
        for r in [
            Outcome::Allow,
            Outcome::Notice("n".into()),
            Outcome::Block("rb".into()),
            Outcome::Undetermined("ru".into()),
        ] {
            let o = combine(r, Driver::Block("db".into()));
            assert!(matches!(&o, Outcome::Block(m) if m.contains("db")), "{o:?}");
        }
    }

    #[test]
    fn report_block_survives_driver_undetermined() {
        let o = combine(
            Outcome::Block("R1 open".into()),
            Driver::Undetermined(vec!["x".into()]),
        );
        assert!(
            matches!(&o, Outcome::Block(m) if m.contains("R1 open") && m.contains("UNCHECKED"))
        );
    }

    #[test]
    fn driver_undetermined_alone_is_a_visible_unchecked_allow() {
        let o = combine(Outcome::Allow, Driver::Undetermined(vec!["x".into()]));
        assert!(matches!(&o, Outcome::Notice(m) if m.contains("UNCHECKED")));
        assert!(render(&o, false).is_some_and(|v| v.get("decision").is_none()));
    }

    #[test]
    fn nothing_to_say_stays_silent_and_allow_messages_are_visible() {
        assert_eq!(combine(Outcome::Allow, Driver::AllowSilent), Outcome::Allow);
        assert_eq!(
            combine(Outcome::Allow, Driver::Allow("m".into())),
            Outcome::Notice("m".into())
        );
    }

    #[test]
    fn report_undetermined_keeps_its_bounded_handling() {
        let o = combine(Outcome::Undetermined("ru".into()), Driver::AllowSilent);
        assert_eq!(o, Outcome::Undetermined("ru".into()));
    }

    #[test]
    fn condukt_block_blocks_over_every_prior_outcome() {
        for r in [
            Outcome::Allow,
            Outcome::Notice("n".into()),
            Outcome::Block("rb".into()),
            Outcome::Undetermined("ru".into()),
        ] {
            let o = combine_condukt(r, Condukt::Block("cb".into()));
            assert!(matches!(&o, Outcome::Block(m) if m.contains("cb")), "{o:?}");
        }
    }

    #[test]
    fn condukt_allow_message_never_hides_a_block() {
        let o = combine_condukt(
            Outcome::Block("rb".into()),
            Condukt::Allow("判定不能".into()),
        );
        assert!(matches!(&o, Outcome::Block(m) if m.contains("rb") && m.contains("判定不能")));
        let o = combine_condukt(Outcome::Allow, Condukt::Allow("判定不能".into()));
        assert_eq!(o, Outcome::Notice("判定不能".into()));
    }

    #[test]
    fn condukt_silent_changes_nothing() {
        let o = combine_condukt(Outcome::Block("rb".into()), Condukt::AllowSilent);
        assert_eq!(o, Outcome::Block("rb".into()));
        assert_eq!(
            combine_condukt(Outcome::Allow, Condukt::AllowSilent),
            Outcome::Allow
        );
    }
}

#[cfg(test)]
mod driver_stop_context_tests {
    use super::*;

    fn blk() -> Driver {
        Driver::Block("work remains".into())
    }

    #[test]
    fn user_stop_turns_block_into_allow_saying_so() {
        for bg in [0usize, 3] {
            let out = driver_with_stop_context(blk(), true, bg);
            assert!(
                matches!(&out, Driver::Allow(m) if m.contains("explicit")),
                "expected Allow, got {out:?}"
            );
        }
    }

    #[test]
    fn background_tasks_do_not_soften_p_driver_block() {
        assert_eq!(driver_with_stop_context(blk(), false, 2), blk());
    }

    #[test]
    fn no_stop_no_background_keeps_block() {
        assert_eq!(driver_with_stop_context(blk(), false, 0), blk());
    }

    #[test]
    fn non_block_inputs_pass_through_for_all_flags() {
        let ins = [
            Driver::AllowSilent,
            Driver::Allow("a".into()),
            Driver::Undetermined(vec!["u".into()]),
        ];
        for d in ins {
            for us in [false, true] {
                for bg in [0usize, 1, 5] {
                    assert_eq!(driver_with_stop_context(d.clone(), us, bg), d);
                }
            }
        }
    }
}
