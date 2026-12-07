//! tdd — a test-first workflow for Claude Code.
//!
//! `red` / `green` / `verify` / `oracle` make test-first a *verifiable*
//! artifact for the `/tdd` skill and for the F->P oracle that
//! `condukt state check-oracle` reads. The Stop hook (`tdd gate`) was
//! discarded by the 2026-12-08 user ruling: its blocks were mostly
//! workarounds or misfires, so the gate and its Stop-only code were removed.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod config;
mod install;
mod proof;
mod runner;
mod transition;
#[cfg(test)]
mod trust_worktree_tests;

use std::path::Path;

use clap::{Parser, Subcommand};

use config::Config;

#[derive(Parser)]
#[command(
    name = "tdd",
    version,
    about = "Test-first workflow for Claude Code: record RED→GREEN proofs (red / green / verify / oracle) so test-first is verifiable."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the tests and require them to FAIL; record the RED proof (test-first).
    Red {
        #[arg(long)]
        task: String,
        /// Test command (defaults to config `test_cmd`).
        #[arg(long)]
        cmd: Option<String>,
        /// Identity (agent/session id) authoring the test. Recorded into the RED
        /// proof; compared against `tdd green --author` under `strict_separation`.
        #[arg(long)]
        author: Option<String>,
    },
    /// Require a RED proof, run the tests, require them to PASS; record GREEN.
    Green {
        #[arg(long)]
        task: String,
        #[arg(long)]
        cmd: Option<String>,
        /// Identity (agent/session id) authoring the implementation. Under
        /// `strict_separation` this must differ from the RED proof's `--author`,
        /// else `tdd green` is rejected (fail-closed).
        #[arg(long)]
        author: Option<String>,
        /// Explicitly opt **out** of strict test/impl author separation for this
        /// run — highest priority, overriding both the config file and the
        /// gate-crate-context default-on. Use when a gate-crate `tdd green`
        /// legitimately runs with a single identity.
        #[arg(long, conflicts_with = "strict_separation")]
        no_strict_separation: bool,
        /// Explicitly opt **in** to strict test/impl author separation for this
        /// run, regardless of context. Highest priority alongside
        /// `--no-strict-separation` (mutually exclusive).
        #[arg(long)]
        strict_separation: bool,
    },
    /// Exit 0 iff both RED and GREEN proofs exist for the task.
    Verify {
        #[arg(long)]
        task: String,
    },
    /// Classify the RED→GREEN transition for a task and print an oracle report as
    /// JSON. Exit 0: a valid Fail→Pass oracle. Exit 1: the proofs were read but
    /// do not form a valid Fail→Pass oracle, including missing/corrupt proofs
    /// (reported as `unknown`). Exit 2: a proof exists but could not be read
    /// (reported as `undetermined`, `valid_fp_oracle: false`).
    Oracle {
        #[arg(long)]
        task: String,
    },
    /// Write a starter ./tdd.toml.
    Init {
        #[arg(long)]
        force: bool,
    },
    /// Remove the tdd Stop hook from ~/.claude/settings.json.
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
    /// Trust this project so its `tdd.toml` `test_cmd` is honored (it is executed
    /// verbatim by `tdd red`/`tdd green`; untrusted by default).
    Trust,
    /// Show the resolved config for the cwd.
    Status,
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Red { task, cmd, author } => proof_command(&task, &cmd, &author, true, None),
        Command::Green {
            task,
            cmd,
            author,
            no_strict_separation,
            strict_separation,
        } => {
            // Tri-state CLI override for strict_separation: an explicit flag
            // (either direction) is `Some(_)` and wins over config/gate-context;
            // neither flag → `None` (defer to config file / gate-crate default).
            // The two flags are mutually exclusive (clap `conflicts_with`).
            let strict_override = if no_strict_separation {
                Some(false)
            } else if strict_separation {
                Some(true)
            } else {
                None
            };
            proof_command(&task, &cmd, &author, false, strict_override)
        }
        Command::Verify { task } => verify_command(&task),
        Command::Oracle { task } => oracle_command(&task),
        Command::Init { force } => exit_on_err(init(force)),
        Command::Uninstall { dry_run } => exit_on_err(install::uninstall(dry_run)),
        Command::Trust => exit_on_err(trust_project()),
        Command::Status => status(),
    }
}

fn exit_on_err(r: anyhow::Result<()>) {
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// `tdd red` / `tdd green`. Manual CLI: non-zero exit signals the skill that the
/// phase precondition (must-fail / must-pass, or — under `strict_separation` —
/// distinct test/impl authorship) was not met.
fn proof_command(
    task: &str,
    cmd: &Option<String>,
    author: &Option<String>,
    is_red: bool,
    strict_override: Option<bool>,
) -> ! {
    let root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let mut cfg = Config::load(&root);
    // An untrusted project tdd.toml: running the default `test_cmd` instead of
    // the project's would record a proof of a different command. Refuse.
    if let Some(p) = &cfg.untrusted_project {
        eprintln!("{}", config::untrusted_reason(p));
        std::process::exit(1);
    }
    // An unreadable / unparseable config: its `test_cmd` and
    // `strict_separation` are unknown, so a proof would be of unknown rules.
    if let Some((p, err)) = &cfg.invalid_config {
        eprintln!("{}", config::invalid_reason(p, err));
        std::process::exit(1);
    }
    // Resolve the effective strict_separation before `green` consumes it:
    // explicit CLI/config > gate-crate-context default-on > global default-off.
    // (`red` records the RED author but never checks separation, so this only
    // affects `green`; resolving unconditionally keeps `cfg` consistent.)
    cfg.strict_separation = cfg.resolve_strict_separation(&root, strict_override);
    let r = if is_red {
        proof::red(&root, &cfg, task, cmd, author)
    } else {
        proof::green(&root, &cfg, task, cmd, author)
    };
    match r {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("tdd: {e}");
            std::process::exit(1);
        }
    }
}

/// Exit `code` with the refusal when the config could not be honored: an
/// untrusted project `tdd.toml`, or a chosen config file that cannot be read /
/// parsed. Its `proof_dir` is then unknown, so reading proofs from the default
/// `.tdd` would answer about a directory the config may not name (CLAUDE.md §3).
fn refuse_on_unhonored_config(cfg: &Config, code: i32) {
    if let Some(p) = &cfg.untrusted_project {
        eprintln!("{}", config::untrusted_reason(p));
        std::process::exit(code);
    }
    if let Some((p, err)) = &cfg.invalid_config {
        eprintln!("{}", config::invalid_reason(p, err));
        std::process::exit(code);
    }
}

/// `tdd verify`: exit 0 only when both proofs exist; exit 1 when one is
/// missing or the config could not be honored ([`refuse_on_unhonored_config`]).
fn verify_command(task: &str) -> ! {
    let root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let cfg = Config::load(&root);
    refuse_on_unhonored_config(&cfg, 1);
    if proof::verify(&root, &cfg, task) {
        println!("✓ tdd: `{task}` has both RED and GREEN proofs (test-first verified)");
        std::process::exit(0);
    }
    eprintln!(
        "✗ tdd: `{task}` is missing a RED or GREEN proof. Run `tdd red --task {task}` then \
         `tdd green --task {task}`."
    );
    std::process::exit(1);
}

/// `tdd oracle`: classify the task's RED→GREEN transition and print a JSON
/// report. A missing/corrupt proof yields `has_red/has_green=false`,
/// `transition="unknown"`, `valid_fp_oracle=false`, exit 1. A proof that exists
/// but cannot be read yields `transition="undetermined"`,
/// `valid_fp_oracle=false`, exit 2 (see `transition::oracle_report`). A
/// Fail→Pass whose RED and GREEN proofs were not recorded with the same test
/// command yields `transition="command_mismatch"`, exit 1 (see
/// `transition::oracle_report_same_cmd`). Exit 0 only for a valid Fail→Pass
/// oracle of one and the same command. A task may hold one slot per test
/// command (see `proof.rs`); with several, the oracle is valid only when EVERY
/// command's RED→GREEN is Fail→Pass (`transition::oracle_report_slots`). The
/// oracle never compares trees; the identity each proof records is for
/// `condukt merge` to compare. A config that could not be honored
/// (untrusted project `tdd.toml`, unreadable / unparseable config) is
/// "cannot determine": the refusal on stderr, no JSON, exit 2.
fn oracle_command(task: &str) -> ! {
    let root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let cfg = Config::load(&root);
    refuse_on_unhonored_config(&cfg, 2);
    let reds = proof::read_slot_proofs(&root, &cfg, task, "red");
    let greens = proof::read_slot_proofs(&root, &cfg, task, "green");
    let (report, code) = transition::oracle_report_slots(reds, greens);
    println!("{report}");
    std::process::exit(code);
}
fn status() {
    let root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let mut cfg = Config::load(&root);
    // Reflect the same gate-crate-context resolution `tdd green` would apply.
    cfg.strict_separation = cfg.resolve_strict_separation(&root, None);
    let src = if Config::project_path(&root).exists() {
        Config::project_path(&root)
    } else if Config::home_path().exists() {
        Config::home_path()
    } else {
        Path::new("(defaults — no config file)").to_path_buf()
    };
    match &cfg.untrusted_project {
        Some(p) => println!(
            "config:        {} is NOT TRUSTED — not honored; `tdd red`/`green` refuse until `tdd trust` \
             is run in this root. Values below are the home/default ones.",
            p.display()
        ),
        None => println!("config:        {}", src.display()),
    }
    if let Some((p, err)) = &cfg.invalid_config {
        println!(
            "config:        {} could not be read or does not parse ({}) — none of its settings \
             are applied; `tdd red`/`green` refuse until it is fixed. Values below are the defaults.",
            p.display(),
            err.trim_end()
        );
    }
    println!("test_cmd:      {}", cfg.test_cmd);
    println!("proof_dir:     {}", cfg.proof_dir);
    println!("state_dir:     {}", cfg.state_dir.display());
    println!("strict_separation: {}", cfg.strict_separation);
}

/// `tdd trust`: add the current project root to the shared workspace-trust list
/// so its `tdd.toml` `test_cmd` is honored by `tdd red`/`tdd green`.
fn trust_project() -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let key = harness_core::trust::add(&root)?;
    println!("✓ trusted {}", key.display());
    let p = Config::project_path(&root);
    if p.exists() {
        println!("tdd will now honor test_cmd from {}", p.display());
    } else {
        println!("(no {} yet — create one with `tdd init`)", p.display());
    }
    Ok(())
}

fn init(force: bool) -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let path = Config::project_path(&root);
    if path.exists() && !force {
        anyhow::bail!(
            "{} already exists (use --force to overwrite)",
            path.display()
        );
    }
    std::fs::write(&path, STARTER_CONFIG)?;
    println!("wrote {}", path.display());
    Ok(())
}

const STARTER_CONFIG: &str = r#"# tdd.toml — test-first workflow for Claude Code.
#
# There is no Stop hook any more (discarded 2026-12-08). The Stop-gate keys
# below (enabled, max_attempts, reset_after_secs, min_added_impl_lines,
# impl_globs, test_path_globs, test_markers) are still parsed so old files load,
# but nothing reads them.
#
# `tdd red`/`tdd green` (driven by the /tdd skill) make test-first verifiable:
# red REQUIRES the tests to fail first; green REQUIRES a prior red then a pass.

enabled = true
max_attempts = 3            # give up (allow stop) after N consecutive blocks
reset_after_secs = 600      # attempt counter resets after this idle gap
min_added_impl_lines = 1    # need a test once this many impl lines are added

# Default command for `tdd red` / `tdd green` (override per call with --cmd).
test_cmd = "cargo test"

# Where RED/GREEN proof artifacts are written (relative to the project root).
proof_dir = ".tdd"

# Files that count as implementation / as tests. Defaults cover Rust, Python,
# TS/JS, Go, Java, Ruby, C/C++, Kotlin, Swift — override to taste.
# impl_globs = ["**/*.rs", "**/*.py", "**/*.ts"]
# test_path_globs = ["**/tests/**", "**/test_*.py", "**/*.spec.*"]
# test_markers = ['#\[\s*test', '\bdef\s+test_', '\bfunc\s+Test\w']

# Opt-in: `tdd green` fail-closed rejects if the RED (test-authoring) identity
# equals the GREEN (implementation) identity. Identity defaults to
# CLAUDE_CODE_SESSION_ID when `--author` is omitted from `tdd red`/`tdd green`
# (not just an honor-system string) — but a single agent can still defeat this
# by passing two different --author overrides; this is HOTL, not a hard
# security boundary. See the /tdd skill for details.
# strict_separation = false
"#;
