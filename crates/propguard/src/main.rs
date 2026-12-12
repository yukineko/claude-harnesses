// テスト内の unwrap/expect は意図的な assert であって fail-open ではないので許可する。
// production 側は workspace の [workspace.lints.clippy] で deny のまま。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
//! propguard — a property gate for Claude Code.
//!
//! `tdd` runs concrete tests: it proves specific cases but never formalizes the
//! *semantic* invariants the generated code must satisfy. propguard closes that
//! gap. On **Stop**, it sources the current task's `done_criteria`, deterministically
//! derives 3–5 semantic *properties* from it (idempotence, error-path-returns-Err,
//! output-schema stability, bounds/monotonicity, no-partial-write, determinism —
//! a keyword taxonomy inspired by PGS, arXiv:2506.18315), checks the generated
//! code against them, and BLOCKS until at least a configured `threshold` of them
//! is verified. In `subprocess` mode that is a measured count of PASSes; in
//! `inject` mode nothing has been judged yet, and the block reason says so
//! rather than reporting the unverified state as a count of failures.
//!
//! Two modes, like reviewgate:
//!   * `inject` — block once per new diff and inject the property checklist so the
//!     running (subscription) agent self-verifies its own code. No API key.
//!   * `subprocess` — run a configured `checker_cmd` that reports one
//!     `PROP <id>: PASS|FAIL` verdict per property; propguard counts the PASSes.
//!
//! Failure modes are split deliberately (mirroring the sibling gates):
//!   * an observed ABSENCE of scope (no git repo, no config file) → exit 0,
//!     allow. An error that leaves the answer UNDETERMINED does not allow: a
//!     config or criteria file that exists but cannot be read/parsed blocks
//!     (`config-unreadable` / `criteria-unreadable`), and see the checker and
//!     panic clauses below (CLAUDE.md §3).
//!   * no done_criteria configured / nothing checkable → allow (never invent a
//!     finding).
//!   * fewer than `threshold` properties satisfied → block (bounded, escapable).
//!   * a *checker* that itself fails → block (bounded) then give up loudly, so a
//!     broken checker can never become a bypass.
//!   * a genuine panic → resolved fail-closed by `harness_core::gate::run::run_guarded`:
//!     the first stop is blocked (the crashed gate cannot certify the stop is
//!     safe), and only a second consecutive crash on the post-block re-entry
//!     (`stop_hook_active`) is allowed through, bounding the block to one
//!     occurrence so the session is never trapped.

mod config;
mod config_refusal;
mod derive;
#[cfg(test)]
mod fault_injection_tests;
mod gate;
mod git;
mod install;
mod model;
mod protection;
mod state;
#[cfg(test)]
mod trust_worktree_tests;

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use serde_json::json;

use config::{Config, Mode};
use gate::Decision;
use model::HookInput;

/// Explicit override for propguard's own session-state directory, read once
/// per invocation. `harness_core::config::home()` (via `dirs::home_dir()`)
/// resolves the real profile directory on Windows through
/// `SHGetKnownFolderPath`, ignoring a `HOME` env override — so tests (and any
/// caller that needs to pin state under an isolated directory) can set
/// `PROPGUARD_STATE_DIR` to bypass `home()` resolution entirely rather than
/// relying on it honoring `HOME`. Unset/empty is a no-op (default
/// `cfg.state_dir` from `Config::load` stands).
fn state_dir_override() -> Option<PathBuf> {
    std::env::var("PROPGUARD_STATE_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

#[derive(Parser)]
#[command(
    name = "propguard",
    version,
    about = "Property gate for Claude Code: derive semantic properties from done_criteria and block on Stop when too few hold.",
    after_help = "  propguard --protects   print what this gate protects, from what, and why"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Stop hook: derive properties from done_criteria and block until enough hold.
    Check,
    /// Show the properties derived from a given done_criteria string (offline).
    Derive {
        /// The done_criteria text to derive properties from.
        criteria: String,
    },
    /// Merge the propguard Stop hook into ~/.claude/settings.json.
    Install {
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the propguard Stop hook from ~/.claude/settings.json.
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
    /// Write a starter ./propguard.toml.
    Init {
        #[arg(long)]
        force: bool,
    },
    /// Show the resolved config + the properties for the current task/cwd.
    Status,
    /// Trust the current project so its ./propguard.toml (incl. checker_cmd) is honored.
    Trust,
    /// Record a ONE-SHOT skip of the next property check for THIS session.
    ///
    /// Replaces the old `.propguard-skip` file in the project root, which sat
    /// in the shared tree and was consumed by whichever session stopped next —
    /// waving that session's legitimate gate through (CLAUDE.md §5 forbids
    /// exactly that under parallel sessions). This one is attributed to the
    /// issuing session, requires a reason, and its consumption is logged.
    Skip {
        /// Why this check is being skipped. Required.
        #[arg(long)]
        reason: String,
    },
}

fn main() {
    // The protection statement (backlog 3a8e3b73), readable without
    // triggering the gate: handled before clap (which requires a subcommand)
    // and before anything reads stdin. A pure print: no verdict.
    if std::env::args().nth(1).as_deref() == Some("--protects") {
        let p = protection::PROTECTION;
        println!("PROTECTS: {}", p.protects);
        println!("AGAINST: {}", p.against);
        println!("GROUNDS: {}", p.grounds);
        std::process::exit(0);
    }
    let cli = Cli::parse();
    match cli.command {
        Command::Check => check_command(),
        Command::Derive { criteria } => derive_command(&criteria),
        Command::Install { dry_run } => exit_on_err(install::install(dry_run)),
        Command::Uninstall { dry_run } => exit_on_err(install::uninstall(dry_run)),
        Command::Init { force } => exit_on_err(init(force)),
        Command::Status => status(),
        Command::Trust => exit_on_err(trust()),
        Command::Skip { reason } => exit_on_err(skip_cmd(&reason)),
    }
}

/// Record a one-shot, session-scoped skip. See `Command::Skip`.
fn skip_cmd(reason: &str) -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let mut cfg = Config::load(&root);
    // The Stop hook applies `state_dir_override()` before it reads the skip (see
    // `check_run`). Issuing one WITHOUT the same override writes the marker into
    // a directory the hook never reads, so the hatch is silently inert whenever
    // `PROPGUARD_STATE_DIR` is set: the command reports success and prints "it
    // applies to THIS session's next stop only", and then the next stop blocks
    // anyway. A hatch that reports having been armed when it was not is worse
    // than no hatch — CLAUDE.md §4 forbids prose that describes behaviour the
    // code does not have, and this is that mismatch in executable form.
    if let Some(dir) = state_dir_override() {
        cfg.state_dir = dir;
    }
    harness_core::gate::run::skip_command("propguard", &cfg.state_dir, reason)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn derive_command(criteria: &str) {
    let cfg = Config::default();
    let props = derive::derive_properties(criteria, cfg.min_properties, cfg.max_properties);
    println!("done_criteria: {}", criteria.trim());
    println!("derived {} propert(y|ies):", props.len());
    for (i, p) in props.iter().enumerate() {
        println!("  {}. [{}] {}", i + 1, p.id, p.title);
        println!("     → {}", p.check_hint);
    }
    println!(
        "block threshold (default): {}",
        cfg.threshold.min(props.len()).max(1)
    );
}

fn trust() -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let key = harness_core::trust::add(&root)?;
    println!("trusted {}", key.display());
    println!(
        "propguard will now honor {}.",
        Config::project_path(&key).display()
    );
    Ok(())
}

fn exit_on_err(r: anyhow::Result<()>) {
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// The Stop hook. Always exits 0 toward Claude (the `decision` field, not the
/// exit code, is what blocks a stop). The fail-closed panic guard lives in
/// `harness_core::gate::run::run_guarded`: a panic here resolves to a `block`
/// decision on the first stop (unknown verdict → restrictive side), and only
/// bounds to `allow` on a second consecutive crash (`stop_hook_active`) so the
/// session cannot be trapped in an endless block loop.
fn check_command() -> ! {
    // A stdin READ ERROR is "cannot determine", never an empty payload
    // (backlog 8004d80f): `read_stop_payload_guarded` blocks (hook mode) and
    // exits. The payload is unknown on Err, so hook-vs-manual mode comes from
    // whether stdin is a terminal (a hook's stdin is a pipe).
    let raw = harness_core::gate::run::read_stop_payload_guarded(
        "propguard",
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
        harness_core::hook::try_read_stdin(),
    );
    let hook = HookInput::parse(&raw);
    let interactive = hook.is_none();
    // On a post-block re-entry Claude Code sets stop_hook_active; the panic guard
    // uses it to bound a fail-closed block to a single occurrence (no turn-trap).
    let stop_hook_active = hook.as_ref().is_some_and(|h| h.stop_hook_active);
    harness_core::gate::run::run_guarded("propguard", interactive, stop_hook_active, move || {
        check_run(hook)
    })
}

fn check_run(hook: Option<HookInput>) -> ! {
    let __start = std::time::Instant::now();
    let interactive = hook.is_none();
    let input = hook.unwrap_or_default();
    let root = input.cwd_or_current();

    if Config::disabled_env() {
        if interactive {
            eprintln!("propguard: disabled (PROPGUARD_DISABLE)");
        }
        harness_core::hook_latency::record("propguard", "", __start.elapsed().as_millis() as u64);
        harness_core::gate::run::exit_allow();
    }

    let mut cfg = Config::load(&root);
    if let Some(dir) = state_dir_override() {
        cfg.state_dir = dir;
    }
    if !cfg.enabled {
        if interactive {
            eprintln!("propguard: disabled in config");
        }
        harness_core::hook_latency::record("propguard", "", __start.elapsed().as_millis() as u64);
        harness_core::gate::run::exit_allow();
    }

    let session = input.session_key();

    // one-shot escape hatch
    if let Some(reason) = harness_core::gate::run::consume_session_skip(
        &cfg.state_dir,
        &session,
        input.stop_hook_active,
    ) {
        state::reset(&cfg.state_dir, &session);
        log_event(&cfg, &session, "skip", &[], &[], 0);
        eprintln!("propguard: session-scoped skip consumed — allowing stop ({reason})");
        harness_core::hook_latency::record(
            "propguard",
            &session,
            __start.elapsed().as_millis() as u64,
        );
        harness_core::gate::run::exit_allow();
    }

    let prior = state::load(&cfg.state_dir, &session);
    let decision = gate::evaluate(&cfg, &root, &prior);
    let decision = handle_checker_outage(decision, &root, &session);

    match decision {
        Decision::Allow {
            tag,
            attempts,
            last_hash,
        } => {
            if attempts == 0 && last_hash.is_empty() {
                state::reset(&cfg.state_dir, &session);
            } else {
                state::save(
                    &cfg.state_dir,
                    &session,
                    &state::SessionState {
                        attempts,
                        last_hash,
                        last_ts: chrono::Local::now().timestamp(),
                    },
                );
            }
            log_event(&cfg, &session, tag, &[], &[], attempts);
            if interactive {
                println!("propguard: allow ({tag})");
            }
            harness_core::hook_latency::record(
                "propguard",
                &session,
                __start.elapsed().as_millis() as u64,
            );
            harness_core::gate::run::exit_allow();
        }
        Decision::Block {
            reason,
            tag,
            files,
            properties,
            attempts,
            last_hash,
        } => {
            state::save(
                &cfg.state_dir,
                &session,
                &state::SessionState {
                    attempts,
                    last_hash,
                    last_ts: chrono::Local::now().timestamp(),
                },
            );
            log_event(&cfg, &session, tag, &files, &properties, attempts);
            emit_overwatch_violations(&root, &session, &properties);
            if interactive {
                eprintln!("{reason}");
                harness_core::hook_latency::record(
                    "propguard",
                    &session,
                    __start.elapsed().as_millis() as u64,
                );
                std::process::exit(1);
            }
            // Repeat ledger: operator ruling 2026-09-18.
            harness_core::repeat::emit_stop_block("propguard", &reason);
            harness_core::hook_latency::record(
                "propguard",
                &session,
                __start.elapsed().as_millis() as u64,
            );
            std::process::exit(0);
        }
    }
}

/// Isolated-vs-systemic outage handling. An outage give-up `Allow` — one of
/// [`gate::OUTAGE_GIVEUP_TAGS`]: `checker-error-giveup`,
/// `git-scan-failed-giveup` or `diff-read-failed-giveup` (propguard could not
/// check the change, retried bounded by `max_attempts`, and gave up) —
/// previously left ZERO fleet signal and always shipped unverified; before
/// CA-propguard-02 only `checker-error-giveup` was handled here. This records
/// the give-up as a fleet-correlatable occurrence under its own outage
/// signature, asks overwatch whether that signature has become *systemic*
/// (recurring across distinct tasks/sessions — not just this one task
/// retrying), and — only if so — rewrites the decision to a fail-closed
/// `Block` via [`gate::escalate_giveup_on_systemic`] plus a durable
/// HIGH-severity human-review-queue escalation. Any other decision (including
/// `truncated-giveup`, every other `Allow` tag and every `Block`) passes
/// through completely unchanged.
///
/// **Recording is fail-soft; READING BACK is not.** Failing to *append* the
/// occurrence, or to record the review finding, is best-effort and ignored (a
/// write outage must not itself change the verdict, and nothing here panics).
/// But if the ledger cannot be *read back* — unreadable file, or a line this
/// build cannot decode — then whether this outage is fleet-wide is
/// **undetermined**, and this returns a `Block` tagged
/// `checker-outage-undetermined` rather than letting the give-up `Allow` ship.
/// See [`gate::escalate_giveup_on_outage_scan`].
fn handle_checker_outage(decision: Decision, root: &Path, session: &str) -> Decision {
    let signature_id = match &decision {
        Decision::Allow { tag, .. } => gate::outage_signature_id(tag),
        Decision::Block { .. } => None,
    };
    let Some(signature_id) = signature_id else {
        return decision;
    };

    let systemic = record_and_check_systemic_outage(root, session, signature_id);
    let decision = gate::escalate_giveup_on_outage_scan(decision, systemic);

    if matches!(
        &decision,
        Decision::Block {
            tag: "checker-outage-systemic",
            ..
        }
    ) {
        let _ = overwatch::store::record_finding(
            root,
            format!("propguard-{signature_id}-systemic"),
            "propguard".to_string(),
            Some("high".to_string()),
            format!(
                "propguard has given up on the same outage ({signature_id}) repeatedly \
                 across multiple tasks/sessions (a fleet-wide outage, not an isolated \
                 flake) — propguard is now failing CLOSED (blocking stops) instead of \
                 shipping unverified code. Investigate checker_cmd / git health; see \
                 `propguard status`."
            ),
            None,
            None,
        );
    }

    decision
}

/// Record this outage occurrence to overwatch's violation stream under the
/// synthetic property id `signature_id` (`checker-outage`, `git-scan-outage`
/// or `diff-read-outage`, see [`gate::outage_signature_id`]; give-ups previously
/// recorded nothing, so the fleet had no signal at all), then query whether
/// that signature has crossed overwatch's systemic-recurrence policy
/// (occurrences >= threshold, spanning >1 distinct task or session — a
/// single task retrying alone is never systemic).
///
/// Returns a [`Determination<bool>`](harness_core::verdict::Determination), so
/// the three answers stay three: `Known(true)` = confirmed systemic,
/// `Known(false)` = checked and isolated, `Undetermined` = the ledger could not
/// be read back and the question has NO answer. The append is still fail-soft
/// (`let _ = ..`): a store we cannot write to is not evidence about recurrence,
/// and the read-back that follows is what decides.
fn record_and_check_systemic_outage(
    root: &Path,
    session: &str,
    signature_id: &str,
) -> harness_core::verdict::Determination<bool> {
    let ts = overwatch::store::now();
    let task_key = format!("propguard:{}", root.display());
    let raw = overwatch::violation::RawViolation {
        property_id: Some(signature_id),
        ..Default::default()
    };
    if let Some(event) = overwatch::violation::build_event(
        overwatch::violation::ViolationSource::Propguard,
        &raw,
        task_key,
        session.to_string(),
        ts,
        None,
    ) {
        let _ = overwatch::store::append_violation(root, &event);
    }

    use harness_core::verdict::Determination;
    let events = match overwatch::store::scan_violations(root) {
        // We appended above, so `Absent` normally means the append failed. It
        // is still a real observation ("no occurrence is on record"), and one
        // occurrence could not be systemic anyway — checked, isolated.
        overwatch::store::ViolationScan::Absent => return Determination::Known(false),
        overwatch::store::ViolationScan::Events(events) => events,
        overwatch::store::ViolationScan::Undetermined => {
            return Determination::undetermined(format!(
                "the overwatch violation ledger is unreadable or holds a line this build \
                     cannot decode, so {signature_id} recurrence could not be counted"
            ))
        }
    };
    let policy = overwatch::violation::RecurrencePolicy::default();
    Determination::Known(
        overwatch::violation::systemic_issues(&events, ts, policy)
            .iter()
            .any(|r| r.signature == format!("propguard:{signature_id}")),
    )
}

/// Record a fleet-level overwatch violation for each failing PROP-* property
/// on a Block decision. **Fail-soft**: this must never change the block
/// reason, exit code, or `state::save` outcome, and must never panic — a
/// broken/unwritable overwatch store is silently ignored (there is no
/// `?`/`unwrap`/`expect` in this path). Called only from the `Decision::Block`
/// arm; `Decision::Allow` emits nothing.
///
/// Resolves the violations.jsonl path and opens it **once** for the whole
/// batch of 3–5 properties, instead of calling `overwatch::store::append_violation`
/// per property: that helper independently re-derives the storage path (a
/// `.git`-ancestor walk + `canonicalize`) and re-opens the file on every call,
/// which is redundant I/O repeated 3–5x on this synchronous, blocking Stop
/// hook path. The set of recorded violations (and their JSON shape) is
/// unchanged — only the path resolution and file handle are shared across
/// the loop.
fn emit_overwatch_violations(root: &Path, session: &str, properties: &[&str]) {
    if properties.is_empty() {
        return;
    }

    let Ok(path) = overwatch::store::violations_path(root) else {
        return;
    };
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };

    let ts = overwatch::store::now();
    let task_key = format!("propguard:{}", root.display());
    for prop_id in properties {
        let raw = overwatch::violation::RawViolation {
            property_id: Some(prop_id),
            ..Default::default()
        };
        let event = overwatch::violation::build_event(
            overwatch::violation::ViolationSource::Propguard,
            &raw,
            task_key.clone(),
            session.to_string(),
            ts,
            None,
        );
        // `build_event` already drops un-bucketable signatures (returns
        // `None`), matching the guard `overwatch::store::append_violation`
        // applies before writing — so every event reaching here is the same
        // one that helper would have persisted.
        if let Some(event) = event {
            if let Ok(json) = serde_json::to_string(&event) {
                let _ = writeln!(file, "{json}");
            }
        }
    }
}

/// Append one JSONL line per decision. Best effort, local only.
fn log_event(
    cfg: &Config,
    session: &str,
    verdict: &str,
    files: &[String],
    properties: &[&str],
    attempt: u32,
) {
    let entry = json!({
        "ts": chrono::Local::now().to_rfc3339(),
        "session": session,
        "verdict": verdict,
        "mode": cfg.mode.as_str(),
        "files": files,
        "properties": properties,
        "attempt": attempt,
    });
    harness_core::gate::run::append_jsonl(&cfg.state_dir, &entry);
}

fn status() {
    let root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let mut cfg = Config::load(&root);
    if let Some(dir) = state_dir_override() {
        cfg.state_dir = dir;
    }
    let src = if Config::project_path(&root).exists() {
        Config::project_path(&root)
    } else if Config::home_path().exists() {
        Config::home_path()
    } else {
        Path::new("(defaults — no config file)").to_path_buf()
    };
    println!("config:         {}", src.display());
    println!("enabled:        {}", cfg.enabled);
    println!("mode:           {}", cfg.mode.as_str());
    if cfg.mode == Mode::Subprocess {
        println!("checker_cmd:    {}", cfg.checker_cmd);
    }
    println!("min_properties: {}", cfg.min_properties);
    println!("max_properties: {}", cfg.max_properties);
    println!("threshold:      {}", cfg.threshold);
    println!("max_attempts:   {}", cfg.max_attempts);
    println!("criteria_file:  {}", cfg.criteria_file);
    println!("state_dir:      {}", cfg.state_dir.display());

    if let Some(p) = &cfg.untrusted_project {
        println!(
            "config error:   {} exists but this root is NOT trusted — not honored; every stop \
             is BLOCKED (config-untrusted) until `propguard trust` is run here",
            p.display()
        );
    }
    if let Some(why) = &cfg.load_error {
        println!(
            "config error:   {why} — built-in defaults shown above; every stop is BLOCKED \
             (config-unreadable) until this is fixed"
        );
    }

    match derive::source_criteria(&cfg, &root) {
        harness_core::verdict::Determination::Known(None) => println!(
            "done_criteria:  (none found — set PROPGUARD_CRITERIA, write {}, or config done_criteria; every stop is allowed)",
            cfg.criteria_file
        ),
        harness_core::verdict::Determination::Undetermined(why) => println!(
            "done_criteria:  UNREADABLE — {why}; every stop is BLOCKED (criteria-unreadable) until \
             the file is readable or removed"
        ),
        harness_core::verdict::Determination::Known(Some(criteria)) => {
            let props = derive::derive_properties(&criteria, cfg.min_properties, cfg.max_properties);
            let threshold = cfg.threshold.min(props.len()).max(1);
            println!("done_criteria:  {}", criteria.trim());
            println!("derived {} propert(y|ies) (block if < {threshold} hold):", props.len());
            for (i, p) in props.iter().enumerate() {
                println!("  {}. [{}] {}", i + 1, p.id, p.title);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// init: write a starter propguard.toml.
// ---------------------------------------------------------------------------

fn init(force: bool) -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    std::fs::create_dir_all(Config::default().state_dir)?;
    let path = Config::project_path(&root);
    if path.exists() && !force {
        anyhow::bail!(
            "{} already exists (use --force to overwrite)",
            path.display()
        );
    }
    std::fs::write(&path, STARTER)?;
    println!("wrote {}", path.display());
    println!("Review the settings, then run `propguard install` once to wire the Stop hook.");
    Ok(())
}

const STARTER: &str = r#"# propguard.toml — property gate for Claude Code.
#
# On Stop, propguard derives 3–5 semantic properties (invariants) from the current
# task's done_criteria and checks the generated code against them before the agent
# can declare done. It blocks when fewer than `threshold` properties hold.
#
#   mode = "inject"     block once per new diff and inject the property checklist;
#                       the running agent self-verifies its code (no API key).
#   mode = "subprocess" run `checker_cmd` as an independent checker that reports
#                       one `PROP <id>: PASS|FAIL` line per property.
#
# done_criteria is sourced (in priority order) from: the PROPGUARD_CRITERIA env
# var, the `criteria_file` below (condukt / the agent writes it), then the inline
# `done_criteria` value here. With no source, every stop is allowed.

enabled = true
mode = "inject"

min_properties = 3        # floor: pad with baseline invariants if criteria is thin
max_properties = 5        # cap (the task formalizes 3–5 properties)
threshold = 3             # block when fewer than this many properties hold
max_attempts = 2          # consecutive rounds before giving up (allow stop)
reset_after_secs = 600    # per-session counter resets after this idle gap
min_changed_files = 1     # don't check fewer than this many changed files
max_diff_bytes = 200000   # cap the diff handed to the hasher / checker

criteria_file = ".propguard-criteria"

# Only files matching `include` (and not `exclude`) are checked. Omit for the
# built-in source-extension defaults.
# include = ["**/*.rs", "**/*.ts", "**/*.py"]
# exclude = ["**/*.lock", "**/node_modules/**", "**/target/**"]

# Inline fallback done_criteria (lowest priority).
# done_criteria = "冪等に再実行でき、失敗時は panic せずエラーを返し、出力スキーマを壊さないこと"

# subprocess mode only: a command that reads the check prompt on stdin and prints
# `PROP <id>: PASS|FAIL` lines on stdout.
# checker_cmd = "claude -p"
# checker_timeout_secs = 300
"#;
