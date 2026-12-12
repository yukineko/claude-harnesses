//! reviewgate — a code-review gate for Claude Code.
//!
//! One binary, one subcommand per job. The `review` subcommand is the **Stop**
//! hook: before the agent can declare a turn done, reviewgate reviews the diff
//! — when a reviewing mode is configured. The built-in default (no config file)
//! is `off`: no review, the stop is allowed. In `inject` mode it blocks the stop and injects a review rubric so the
//! running (subscription) agent reviews its own changes; in `subprocess` mode it
//! runs an independent reviewer and blocks only when issues are reported. It is
//! the "is this good code?" complement to donegate's "does it actually run?".
//!
//! `clippy::panic` (along with `unwrap_used`/`expect_used`) is now enforced via
//! this crate's `[lints] workspace = true` in `Cargo.toml`, which inherits the
//! aggregated `[workspace.lints.clippy]` in the root `Cargo.toml` — this used to
//! be a hand-placed `#![deny(clippy::panic)]` here; it moved to the shared
//! aggregation point instead of being duplicated.
//!
//! Failure modes are split deliberately:
//!   * no git repo → exit 0, allow the stop (nothing to review).
//!   * a config file that exists but is unreadable / unparseable / names an
//!     unknown `mode` → block `config-invalid` (undetermined, never the `off`
//!     default).
//!   * a real review finding (subprocess) or a not-yet-reviewed diff (inject) →
//!     block on purpose, with an actionable reason.
//!   * a *reviewer* that fails (subprocess crash / timeout / unusable output) is
//!     NOT treated as a harness error: it blocks (bounded by max_attempts, with
//!     an escapable reason) rather than silently allowing, so a broken reviewer
//!     can't become a bypass. See `review::decide_subprocess`.
//!   * a diff too large to review whole (truncated to `max_diff_bytes`) is NOT a
//!     harness error: its dropped tail is unreviewed, so it blocks (bounded by
//!     `max_attempts`, with an escapable reason) rather than silently allowing —
//!     otherwise the tail would bypass the gate. See `review::decide_truncated`.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod config;
mod git;
mod install;
mod model;
mod review;
mod state;
#[cfg(test)]
mod trust_worktree_tests;

use std::path::Path;

use clap::{Parser, Subcommand};
use serde_json::json;

use config::{Config, Mode};
use model::HookInput;
use review::Decision;

#[derive(Parser)]
#[command(
    name = "reviewgate",
    version,
    about = "Code-review gate for Claude Code: review the diff on Stop; block until reviewed."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Stop hook: review the diff; block the stop until it has been reviewed.
    Review,
    /// Merge the reviewgate Stop hook into ~/.claude/settings.json.
    Install {
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the reviewgate Stop hook from ~/.claude/settings.json.
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
    /// Write a starter ./reviewgate.toml.
    Init {
        #[arg(long)]
        force: bool,
    },
    /// Show the resolved config + what would be reviewed for the cwd.
    Status,
    /// Trust the current project so its ./reviewgate.toml (incl. reviewer_cmd) is
    /// honored. Until trusted, a repo-shipped reviewgate.toml is ignored.
    Trust,
    /// Record a ONE-SHOT skip of the next stop review for THIS session.
    ///
    /// Replaces the old `.reviewgate-skip` file in the project root, which sat
    /// in the shared tree and was consumed by whichever session stopped next —
    /// waving that session's legitimate gate through (CLAUDE.md §5 forbids
    /// exactly that under parallel sessions). This one is attributed to the
    /// issuing session, requires a reason, and its consumption is logged.
    Skip {
        /// Why this review is being skipped. Required.
        #[arg(long)]
        reason: String,
    },
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Review => review_command(),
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
    let cfg = Config::load(&root);
    harness_core::gate::run::skip_command("reviewgate", &cfg.state_dir, reason)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Trust the current project root so its `./reviewgate.toml` is honored.
fn trust() -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let key = harness_core::trust::add(&root)?;
    println!("trusted {}", key.display());
    println!(
        "reviewgate will now honor {}.",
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
/// exit code, is what blocks a stop). Returns exit 1 only in manual CLI mode
/// (nothing on stdin; a non-empty but unparseable payload stays in hook mode).
///
/// The panic barrier lives in `harness_core::gate::run`. It is deliberately
/// NOT a "never break the turn" guard — CLAUDE.md §1 names that phrase in a
/// verdict-path docstring as a red flag, because it is what justified mapping
/// panics to `allow`. This barrier is fail-closed and merely bounded: a
/// panic in `review_run` fails CLOSED in hook mode (emits a `decision:block`,
/// bounded to one block via `stop_hook_active`) and is surfaced (exit 1) in
/// manual CLI mode. Real `process::exit` calls inside `review_run` terminate
/// directly, so only genuine panics ever reach the guard.
fn review_command() -> ! {
    // A stdin READ ERROR is "cannot determine", never an empty payload
    // (backlog 8004d80f): `read_stop_payload_guarded` blocks (hook mode) and
    // exits. The payload is unknown on Err, so hook-vs-manual mode comes from
    // whether stdin is a terminal (a hook's stdin is a pipe).
    let raw = harness_core::gate::run::read_stop_payload_guarded(
        "reviewgate",
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
        harness_core::hook::try_read_stdin(),
    );
    let hook = HookInput::parse(&raw);
    // Manual CLI mode only when NOTHING arrived on stdin. A non-empty payload
    // that fails to parse is still Claude Code calling the hook: treating it
    // as manual mode would turn a block into stderr + exit 1 instead of the
    // `decision:block` JSON the hook protocol reads (audit P8).
    let interactive = raw.trim().is_empty();
    if hook.is_none() && !interactive {
        eprintln!(
            "reviewgate: WARNING hook payload could not be parsed — reviewing the current \
             directory in hook mode (the verdict is still emitted as hook JSON)."
        );
    }
    // On a post-block re-entry Claude Code sets stop_hook_active; the panic guard
    // uses it to bound a fail-closed block to a single occurrence (no turn-trap).
    let stop_hook_active = hook.as_ref().is_some_and(|h| h.stop_hook_active);
    harness_core::gate::run::run_guarded("reviewgate", interactive, stop_hook_active, move || {
        review_run(hook, interactive)
    })
}

/// Exit 0 = allow the stop. `review_run` never returns, so the wrapper cannot
/// record its allow: this does (DoD-C3 R2; one verdict line per call, a block
/// already recorded by `emit_stop_block` wins).
fn allow_exit() -> ! {
    harness_core::usage_log::record_gate_verdict_or_warn(
        harness_core::usage_log::Outcome::Allow,
        None,
    );
    std::process::exit(0);
}

fn review_run(hook: Option<HookInput>, interactive: bool) -> ! {
    let __start = std::time::Instant::now();
    let input = hook.unwrap_or_default();
    let root = input.cwd_or_current();

    if Config::disabled_env() {
        if interactive {
            eprintln!("reviewgate: disabled (REVIEWGATE_DISABLE)");
        }
        harness_core::hook_latency::record("reviewgate", "", __start.elapsed().as_millis() as u64);
        allow_exit();
    }

    let cfg = Config::load(&root);
    if let Some(e) = &cfg.load_error {
        eprintln!(
            "reviewgate: WARNING config could not be loaded ({e}) — its settings are NOT in \
             effect; the stop is BLOCKED as config-invalid (not silently run with the `off` \
             default). Fix the file (see `reviewgate status`)."
        );
    }
    if !cfg.enabled {
        if interactive {
            eprintln!("reviewgate: disabled in config");
        }
        harness_core::hook_latency::record("reviewgate", "", __start.elapsed().as_millis() as u64);
        allow_exit();
    }

    // `mode = "off"` (also the built-in default when NO config file exists):
    // the gate is disabled — a verdict-free path like `enabled = false`, not
    // an error resolved to allow. Guarded on `config_invalid` because an
    // invalid/unreadable config leaves `mode` at the `Off` placeholder: that
    // is undetermined and must reach the config-invalid block below.
    // Also guarded on `untrusted_project`: an untrusted project file leaves
    // `mode` at the `Off` default, which is a refusal to honor it, not a choice.
    if cfg.mode == Mode::Off && cfg.config_invalid.is_none() && cfg.untrusted_project.is_none() {
        if interactive {
            eprintln!("reviewgate: mode = off (no review configured)");
        }
        harness_core::hook_latency::record("reviewgate", "", __start.elapsed().as_millis() as u64);
        allow_exit();
    }

    let session = input.session_key();

    // one-shot escape hatch
    if let Some(reason) = harness_core::gate::run::consume_session_skip(
        &cfg.state_dir,
        &session,
        input.stop_hook_active,
    ) {
        state::reset(&cfg.state_dir, &session);
        log_event(&cfg, &session, "skip", &[], 0);
        eprintln!("reviewgate: session-scoped skip consumed — allowing stop ({reason})");
        harness_core::hook_latency::record(
            "reviewgate",
            &session,
            __start.elapsed().as_millis() as u64,
        );
        allow_exit();
    }

    // A value we read but cannot interpret (unknown `mode`, backlog 7d56f1e3)
    // is undetermined, not a mode choice: block before `review::evaluate`, so
    // it fires even when nothing is reviewable. After the enabled check and
    // the session skip, which stay the escape hatches. Same emit path as the
    // `Decision::Block` arm below (including the repeat-ledger waiver).
    if let Some(why) = &cfg.config_invalid {
        let tag = "config-invalid";
        let reason = config_invalid_reason(why);
        log_event(&cfg, &session, tag, &[], 0);
        emit_violation(&root, &session, tag);
        harness_core::hook_latency::record(
            "reviewgate",
            &session,
            __start.elapsed().as_millis() as u64,
        );
        if interactive {
            eprintln!("{reason}");
            std::process::exit(1);
        }
        harness_core::repeat::emit_stop_block("reviewgate", &reason);
        allow_exit();
    }

    // A project reviewgate.toml exists but the root is untrusted: its settings
    // are not honored, and that is a refusal to judge — never the `Off`
    // default (CLAUDE.md §3; trust inheritance removed 2026-11-08). Same emit
    // path as config-invalid; the session skip above stays the escape hatch.
    if let Some(p) = &cfg.untrusted_project {
        let tag = "config-untrusted";
        let reason = config_untrusted_reason(p);
        log_event(&cfg, &session, tag, &[], 0);
        emit_violation(&root, &session, tag);
        harness_core::hook_latency::record(
            "reviewgate",
            &session,
            __start.elapsed().as_millis() as u64,
        );
        if interactive {
            eprintln!("{reason}");
            std::process::exit(1);
        }
        harness_core::repeat::emit_stop_block("reviewgate", &reason);
        allow_exit();
    }

    let prior = state::load(&cfg.state_dir, &session);
    // Only the checkout the hook runs in is judged (user ruling 2026-11-08:
    // "donegateそのものが他のworktreeを見たり検証したりテストしたりすることは禁止とする。
    // 他のgateでも禁止とする"). Other worktrees the session wrote into are not
    // read, reviewed or tested here, and nothing reviews them in its place.
    let decision = review::evaluate(&cfg, &root, &prior, &input.transcript_path);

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
            log_event(&cfg, &session, tag, &[], attempts);
            // An allow that lets a KNOWN violation through must still reach the
            // violation stream, or the miss is invisible to its consumers.
            if tag == review::VIOLATION_GIVEUP_TAG {
                emit_violation(&root, &session, tag);
            }
            if interactive {
                println!("reviewgate: allow ({tag})");
            } else if tag == review::INJECT_GIVEUP_TAG {
                // The give-up lets an unreviewed diff through; an empty stdout
                // would read as "reviewed, nothing found". Announce it.
                println!(
                    "{}",
                    json!({
                        "systemMessage": format!(
                            "reviewgate: {}",
                            review::inject_giveup_message(cfg.max_attempts)
                        )
                    })
                );
            }
            harness_core::hook_latency::record(
                "reviewgate",
                &session,
                __start.elapsed().as_millis() as u64,
            );
            allow_exit();
        }
        Decision::Block {
            reason,
            tag,
            files,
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
            log_event(&cfg, &session, tag, &files, attempts);
            emit_violation(&root, &session, tag);
            if interactive {
                eprintln!("{reason}");
                harness_core::hook_latency::record(
                    "reviewgate",
                    &session,
                    __start.elapsed().as_millis() as u64,
                );
                std::process::exit(1);
            }
            // Repeat ledger: operator ruling 2026-09-18.
            harness_core::repeat::emit_stop_block("reviewgate", &reason);
            harness_core::hook_latency::record(
                "reviewgate",
                &session,
                __start.elapsed().as_millis() as u64,
            );
            allow_exit();
        }
    }
}

/// The user/agent-visible block reason for [`Config::config_invalid`].
fn config_invalid_reason(why: &str) -> String {
    format!(
        "🚧 reviewgate: config-invalid — 設定値を解釈できません: {why}\n\n\
         `mode` に指定できる値は \"off\" (既定) / \"inject\" / \"subprocess\" (別名: reviewer / independent) です。\
         綴り間違いをどちらかのモードに推測で割り当てると、独立レビューが自己レビューへ黙って降格する\
         (または意図しない reviewer_cmd の起動が走る) ため、この停止をブロックしています。\n\n\
         前に進むには次のいずれか:\n\
         - 設定ファイルの `mode` を修正する (`reviewgate status` で対象ファイルを確認)。\n\
         - このチェックを1回だけスキップ: `reviewgate skip --reason ...` を実行 (理由を1行)。\n\
         - reviewgate を完全に無効化: 環境変数 REVIEWGATE_DISABLE=1。"
    )
}

fn config_untrusted_reason(path: &std::path::Path) -> String {
    format!(
        "🚧 reviewgate: config-untrusted — REFUSING TO JUDGE. {} exists, but this project root \
         is not on the workspace-trust list, so its settings are not honored. That is a refusal, \
         not a pass: falling back to the `off` default would silently skip the review this \
         project declared.\n\n\
         Remedy: run `reviewgate trust` in this root, or create the worktree through the session \
         init (scripts/session-worktree-init.py) or condukt, which register it at creation. \
         Trust is not inherited from the main working tree.\n\
         One stop only: `reviewgate skip --reason ...`.",
        path.display()
    )
}

/// Append one JSONL line per decision. Best effort, local only.
/// Record a fleet-level violation for a blocking review verdict (or for the
/// `review-giveup` allow, which lets a known violation through), for
/// cross-gate correlated-error detection (`overwatch::violation`). Fail-soft:
/// never changes the gate's exit code/stdout, never panics if the overwatch
/// store is unwritable (mirrors donegate's `emit_violations`,
/// crates/donegate/src/main.rs). `task_key` is set to the session id (see
/// that function's doc comment for why: a Stop-hook gate has no separate
/// "task" concept below the session/turn it fires in).
fn emit_violation(root: &std::path::Path, session: &str, tag: &str) {
    let raw = overwatch::violation::RawViolation {
        check_kind: Some(tag),
        ..Default::default()
    };
    let event = overwatch::violation::build_event(
        overwatch::violation::ViolationSource::Reviewgate,
        &raw,
        session.to_string(),
        session.to_string(),
        overwatch::store::now(),
        None,
    );
    if let Some(event) = event {
        let _ = overwatch::store::append_violation(root, &event);
    }
}

fn log_event(cfg: &Config, session: &str, verdict: &str, files: &[String], attempt: u32) {
    let entry = json!({
        "ts": chrono::Local::now().to_rfc3339(),
        "session": session,
        "verdict": verdict,
        "mode": cfg.mode.as_str(),
        "files": files,
        "attempt": attempt,
    });
    harness_core::gate::run::append_jsonl(&cfg.state_dir, &entry);
}

fn status() {
    let root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let cfg = Config::load(&root);
    let src = if Config::project_path(&root).exists() {
        Config::project_path(&root)
    } else if Config::home_path().exists() {
        Config::home_path()
    } else {
        Path::new("(defaults — no config file)").to_path_buf()
    };
    match &cfg.load_error {
        Some(e) => println!(
            "config:        {} (FAILED to load: {e} — built-in defaults in effect)",
            src.display()
        ),
        None => match &cfg.untrusted_project {
            Some(p) => println!(
                "config:        {} is NOT TRUSTED — not honored; stops are BLOCKED \
                 (config-untrusted) until `reviewgate trust` is run in this root. Values below \
                 are the home/default ones.",
                p.display()
            ),
            None => println!("config:        {}", src.display()),
        },
    }
    println!("enabled:       {}", cfg.enabled);
    match &cfg.config_invalid {
        Some(why) => println!(
            "mode:          config-invalid ({why} — valid: \"off\" / \"inject\" / \"subprocess\" \
             [aliases reviewer, independent]); stops are BLOCKED (a repeat of the same block in a \
             session is waived with a systemMessage) until fixed"
        ),
        None => println!("mode:          {}", cfg.mode.as_str()),
    }
    if cfg.mode == Mode::Subprocess {
        println!("reviewer_cmd:  {}", cfg.reviewer_cmd);
    }
    println!("max_attempts:  {}", cfg.max_attempts);
    println!("state_dir:     {}", cfg.state_dir.display());
    match git::changed_files(&root) {
        git::ChangeScan::NotRepo => {
            println!("changed:       (not a git repo — nothing to review)")
        }
        git::ChangeScan::Failed => println!(
            "changed:       (git scan FAILED — a git command errored; stop would be BLOCKED)"
        ),
        git::ChangeScan::Files(changed) => {
            let files = review::reviewable_files(&cfg, &changed);
            println!(
                "changed:       {} file(s), {} reviewable",
                changed.len(),
                files.len()
            );
            for f in files.iter().take(20) {
                println!("  - {f}");
            }
            if files.len() > 20 {
                println!("  … (+{} more)", files.len() - 20);
            }
            if files.len() < cfg.min_changed_files {
                println!(
                    "(below min_changed_files={} — stop would be allowed)",
                    cfg.min_changed_files
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// init: write a starter reviewgate.toml.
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
    println!("Review the settings, then run `reviewgate install` once to wire the Stop hook.");
    Ok(())
}

const STARTER: &str = r#"# reviewgate.toml — code-review gate for Claude Code.
#
# On Stop, reviewgate reviews the diff before the agent can declare done.
#   mode = "off"        no review (the built-in default when no config exists).
#   mode = "inject"     block once per new diff and inject a rubric; the running
#                       agent reviews its own changes (no API key).
#   mode = "subprocess" run `reviewer_cmd` as an independent reviewer and block
#                       only when it reports issues.

enabled = true
mode = "inject"

max_attempts = 2          # consecutive review rounds before giving up (allow stop)
reset_after_secs = 600    # per-session counter resets after this idle gap
min_changed_files = 1     # don't bother reviewing fewer than this many files
max_diff_bytes = 200000   # cap the diff handed to the hasher / reviewer

# Only files matching `include` (and not `exclude`) are reviewed. Omit to use
# the built-in source-extension defaults.
# include = ["**/*.rs", "**/*.ts", "**/*.py"]
# exclude = ["**/*.lock", "**/node_modules/**", "**/target/**"]

# The checklist injected into the model / handed to the reviewer. Omit for the
# built-in default rubric.
# rubric = """
# - 正しさ: 境界・エッジケース、off-by-one、null/None
# - エラー処理 / セキュリティ / 並行性 / テスト / 設計
# """

# subprocess mode only: a command that reads the review prompt on stdin and
# prints findings on stdout ("LGTM" = clean).
# reviewer_cmd = "claude -p"
# reviewer_timeout_secs = 300
"#;

#[cfg(test)]
mod violation_emission_tests {
    use super::emit_violation;
    use crate::config::HOME_ENV_LOCK;

    // Shares `config::HOME_ENV_LOCK` with `config::tests` — see that static's
    // doc comment for why a locally scoped lock is not enough to prevent
    // cross-module races on `$HOME`.
    #[test]
    fn emit_violation_records_a_reviewgate_event() {
        let _guard = HOME_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_home = std::env::var_os("HOME");
        let temp_home = std::env::temp_dir().join(format!(
            "reviewgate-emit-violation-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&temp_home).expect("create temp HOME");
        std::env::set_var("HOME", &temp_home);

        let root = temp_home.join("project");
        std::fs::create_dir_all(&root).expect("create project root");
        emit_violation(&root, "session-x", "blocked-review");

        let events = overwatch::store::scan_violations(&root)
            .events_or_empty()
            .expect("read_violations");

        match prev_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&temp_home);

        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].source,
            overwatch::violation::ViolationSource::Reviewgate
        );
        assert_eq!(events[0].signature, "reviewgate:blocked-review");
    }

    #[test]
    fn emit_violation_with_clean_tag_records_nothing() {
        // "clean"/"allow" tags never reach emit_violation in production (it's
        // only called from the Decision::Block arm) — this pins that an empty
        // tag specifically is dropped, matching build_event's "no usable
        // discriminator" contract rather than silently bucketing it.
        let _guard = HOME_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_home = std::env::var_os("HOME");
        let temp_home = std::env::temp_dir().join(format!(
            "reviewgate-emit-violation-empty-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&temp_home).expect("create temp HOME");
        std::env::set_var("HOME", &temp_home);

        let root = temp_home.join("project");
        std::fs::create_dir_all(&root).expect("create project root");
        emit_violation(&root, "session-x", "");

        let events = overwatch::store::scan_violations(&root)
            .events_or_empty()
            .expect("read_violations");

        match prev_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&temp_home);

        assert!(events.is_empty());
    }
}
