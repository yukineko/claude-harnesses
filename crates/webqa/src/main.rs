//! webqa — Web QA gate plugin (Playwright).
mod check;
mod config;
mod gate;
mod git;
mod report;
mod trust;
mod weaken;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

use harness_core::hook::HookInput;

#[derive(Parser)]
#[command(name = "webqa", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Stop hook gate: run the Playwright specs mapped to the touched web files;
    /// block the stop until they pass.
    Gate,
    /// Record the current `webqa.toml` of this project (git top level of the
    /// cwd) as trusted. The gate refuses to run an untrusted or changed config.
    Trust,
    /// Detect test-weakening edits to Playwright specs.
    /// Exit 0 clean, 1 findings, 2 undetermined.
    WeakenCheck {
        /// Read a unified diff from this file instead of `git diff --cached`.
        #[arg(long)]
        diff_file: Option<PathBuf>,
    },
    /// Completion checks carried over from sitecraft (PLAN invariant 7).
    /// Exit 0 clean, 1 violation, 2 undetermined.
    Check {
        #[command(subcommand)]
        cmd: CheckCmd,
    },
}

#[derive(Subcommand)]
enum CheckCmd {
    /// Open every page of a static site directory (served on loopback) or one
    /// running origin URL in Playwright; report console errors, page errors,
    /// same-origin asset failures and broken links. Env WEBQA_NODE = node.
    Pages {
        /// Static site directory, or an http(s):// origin.
        target: String,
    },
    /// Secrets in `dist`, dangerous HTML sinks in `src/**` + `index.html`,
    /// and `npm audit` high/critical. Env WEBQA_NPM = npm.
    Security {
        /// Project directory.
        project_dir: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.cmd {
        Cmd::Gate => gate_command(),
        Cmd::Trust => trust_command(),
        Cmd::WeakenCheck { diff_file } => weaken::report(&weaken::run(diff_file.as_deref())),
        Cmd::Check { cmd } => match cmd {
            CheckCmd::Pages { target } => {
                check::report("webqa check pages", &check::pages::run(&target))
            }
            CheckCmd::Security { project_dir } => {
                check::report("webqa check security", &check::security::run(&project_dir))
            }
        },
    };
    std::process::exit(code);
}

/// Per-session attempt-counter / scratch dir: `$WEBQA_STATE_DIR`, else `~/.webqa`.
fn state_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("WEBQA_STATE_DIR") {
        return PathBuf::from(d);
    }
    match std::env::var_os("HOME") {
        Some(h) => PathBuf::from(h).join(".webqa"),
        None => std::env::temp_dir().join("webqa-state"),
    }
}

/// Project root for `webqa trust`: the git top level of the cwd; outside any
/// repository the cwd itself (the gate still blocks a configured non-git
/// root, so trusting one grants nothing). Any other git failure is an error.
fn trust_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("cannot read cwd: {e}"))?;
    match git::toplevel(&cwd) {
        Ok(r) => Ok(r),
        Err(git::TopLevelErr::NotARepo(_)) => Ok(cwd),
        Err(git::TopLevelErr::Failed(e)) => Err(format!("cannot resolve the project root: {e}")),
    }
}

fn trust_command() -> i32 {
    let root = match trust_root() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("webqa trust: {e}");
            return 1;
        }
    };
    let cfg = config::path_for(&root);
    match trust::record(&state_dir(), &root, &cfg) {
        Ok(h) => {
            println!("webqa: trusted {} (sha256 {h})", cfg.display());
            0
        }
        Err(e) => {
            eprintln!("webqa trust: {e}");
            1
        }
    }
}

/// The Stop hook. A stdin READ ERROR is "cannot determine", never an empty
/// payload (backlog 8004d80f): it used to be discarded with `let _ =` and the
/// empty buffer ran manual-CLI mode, which allowed the stop.
/// `read_stop_payload_guarded` blocks (hook mode) and exits instead; the
/// payload is unknown on Err, so hook-vs-manual mode comes from whether stdin
/// is a terminal (a hook's stdin is a pipe).
fn gate_command() -> ! {
    let raw = harness_core::gate::run::read_stop_payload_guarded(
        "webqa",
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
        harness_core::hook::try_read_stdin(),
    );
    let hook = HookInput::parse(&raw);
    let interactive = hook.is_none();
    let active = hook.as_ref().is_some_and(|h| h.stop_hook_active);
    // Panic barrier: fail-closed (a crashed gate blocks), bounded per session.
    harness_core::gate::run::run_guarded("webqa", interactive, active, move || gate_run(hook))
}

fn gate_run(hook: Option<HookInput>) -> ! {
    let interactive = hook.is_none();
    let input = hook.unwrap_or_default();
    let cwd = input.cwd_or_current();
    let session = input.session_key();
    let dir = state_dir();
    // The project root is the git top level of the hook cwd, so a stop in a
    // subdirectory still finds `webqa.toml`. Unresolvable = undetermined.
    // Outside any repository (observed), the cwd is the only candidate: no
    // `webqa.toml` there = not configured; one there = undetermined (its
    // touched files cannot be listed). Any other git failure = undetermined.
    let root = match git::toplevel(&cwd) {
        Ok(r) => r,
        Err(git::TopLevelErr::NotARepo(e)) => match config::load(&cwd) {
            config::Loaded::Absent => not_configured(&cwd),
            _ => {
                let v = harness_core::verdict::Verdict::undetermined(format!(
                    "{} exists but {} is not a git repository: {e}",
                    config::FILE_NAME,
                    cwd.display()
                ));
                finish(&v, config_defaults(), &dir, &session, interactive)
            }
        },
        Err(e) => {
            let v = harness_core::verdict::Verdict::undetermined(format!(
                "cannot resolve the project root: {}",
                e.message()
            ));
            finish(&v, config_defaults(), &dir, &session, interactive)
        }
    };

    let cfg = match config::load(&root) {
        config::Loaded::Absent => not_configured(&root),
        config::Loaded::Config(c, bytes) => {
            // The command is spawned only from content the user approved;
            // the hashed bytes are the parsed bytes (one read).
            let refusal = match trust::check_bytes(&dir, &root, &config::path_for(&root), &bytes) {
                trust::Trust::Trusted => None,
                trust::Trust::Untrusted(why) => Some(format!("untrusted config: {why}")),
                trust::Trust::Undetermined(why) => Some(format!(
                    "untrusted config (trust cannot be established): {why}"
                )),
            };
            if let Some(why) = refusal {
                // Nothing from an unapproved file is honoured, including its
                // give-up budget: the built-in default bounds this block.
                let v = harness_core::verdict::Verdict::undetermined(why);
                finish(&v, config_defaults(), &dir, &session, interactive)
            }
            *c
        }
        config::Loaded::Undetermined(why) => {
            // Cannot read the declaration: judge it undetermined, bounded like
            // any other block (default attempt budget).
            let v = harness_core::verdict::Verdict::undetermined(why);
            finish(&v, config_defaults(), &dir, &session, interactive)
        }
    };

    let v = gate::evaluate(&cfg, &root, &dir.join("runs"));
    finish(&v, trusted_budget(&cfg), &dir, &session, interactive)
}

/// Bounds for a trusted `max_attempts` (a sane floor and ceiling).
const MIN_ATTEMPTS: u32 = 1;
const MAX_ATTEMPTS: u32 = 10;

/// Give-up budget from a *trusted* config: `max_attempts` clamped to
/// `MIN_ATTEMPTS..=MAX_ATTEMPTS`. Untrusted/undetermined configs never reach
/// this; they use [`config_defaults`].
fn trusted_budget(cfg: &config::Config) -> (u32, i64) {
    (
        cfg.max_attempts.clamp(MIN_ATTEMPTS, MAX_ATTEMPTS),
        cfg.reset_after_secs,
    )
}

fn not_configured(root: &std::path::Path) -> ! {
    eprintln!(
        "webqa: not configured ({} not found in {}); nothing to check",
        config::FILE_NAME,
        root.display()
    );
    harness_core::gate::run::exit_allow();
}

/// Built-in give-up budget, used whenever the config is absent from trust
/// (untrusted, unreadable, unparseable, undetermined).
fn config_defaults() -> (u32, i64) {
    (3, 1800)
}

fn finish(
    v: &harness_core::verdict::Verdict,
    budget: (u32, i64),
    dir: &std::path::Path,
    session: &str,
    interactive: bool,
) -> ! {
    use harness_core::gate::state;
    use harness_core::verdict::Verdict;
    let (max_attempts, reset_after) = budget;
    let text = match v {
        Verdict::Clean(_) => {
            state::reset(dir, session);
            harness_core::gate::run::exit_allow();
        }
        Verdict::Violation(r) => format!("webqa: BLOCKED - {}", r.as_str()),
        Verdict::Undetermined(u) => {
            format!("webqa: BLOCKED - undetermined: {}", u.as_str())
        }
    };
    let attempt = state::bump(dir, session, reset_after);
    if interactive {
        eprintln!("{text}");
        std::process::exit(1);
    }
    if attempt > max_attempts {
        state::reset(dir, session);
        eprintln!("{text}");
        println!(
            "{}",
            serde_json::json!({
                "systemMessage": format!(
                    "webqa gave up after {max_attempts} blocked stops and is allowing this stop. \
                     NOTHING WAS VERIFIED: the web QA is still failing or undetermined. Last result: {text}"
                )
            })
        );
        harness_core::gate::run::exit_allow();
    }
    // DoD-C3 R2: the one verdict line, recorded before the block is printed.
    harness_core::usage_log::record_gate_verdict_or_warn(
        harness_core::usage_log::Outcome::Block,
        None,
    );
    println!(
        "{}",
        serde_json::json!({
            "decision": "block",
            "reason": format!("{text}\n(attempt {attempt}/{max_attempts}; fix the cause and stop again)"),
        })
    );
    std::process::exit(0);
}
