//! `condukt policy route` / `condukt policy agree` (harness-askroute R2/R3).
//!
//! * `route` publishes [`riskgrade::route::route`], the single decision point
//!   for "the AI proceeds and records" vs "a human confirms".
//! * `agree` resolves the Phase 3 consent of a decomposition without asking a
//!   human only when EVERY action routes to `Proceed`. Anything else (a
//!   Confirm, an undetermined action, an empty or unreadable action list)
//!   leaves the question to the skill's `AskUserQuestion`.
//!
//! Both subcommands take their flags as raw trailing arguments and parse them
//! here so that an unknown flag exits **1** (invalid call), never clap's
//! default 2, which in this contract means "confirm / ask".
//!
//! Commands are read only from the decomposition's schedule tasks' declared
//! `commands` (via [`schedule::task_commands`]); there is deliberately no
//! `--command` flag on `agree`, so the caller cannot declare its own way out
//! of a Confirm.

use crate::gatelog::{self, GateDecision};
use crate::model::Decomposition;
use crate::schedule;
use clap::Parser;
use harness_core::verdict::Determination;
use riskgrade::classify::{classify_change, RiskAssessment};
use riskgrade::diffrisk::SensitiveConfig;
use riskgrade::route::{route, Route};
use std::path::{Path, PathBuf};

/// Parse `args` with clap, exiting 1 (not clap's 2) on any usage error.
/// `--help` / `--version` still exit 0.
fn parse_or_exit1<P: Parser>(bin: &str, args: &[String]) -> P {
    match P::try_parse_from(std::iter::once(bin.to_string()).chain(args.iter().cloned())) {
        Ok(p) => p,
        Err(e) => {
            let code = if e.use_stderr() { 1 } else { 0 };
            let _ = e.print();
            std::process::exit(code);
        }
    }
}

/// `condukt policy route` / `condukt policy agree` (flattened into `PolicyAction`).
#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Decide whether the AI proceeds or a human confirms one action
    /// (`riskgrade::route::route`). Flags: `--command <c>` (repeatable) |
    /// `--no-commands`, `--prose <text>`, `--journal-dir <dir>`. stdout
    /// `{"route":"proceed"}` exit 0 / `{"route":"confirm"}` exit 2 (journaled
    /// to gate-decisions.jsonl); an invalid call (unknown flag) exits 1.
    /// Neither `--command` nor `--no-commands` = commands undeclared =
    /// undetermined = confirm. A proceed is journaled by the caller (`agree`).
    Route {
        #[arg(num_args = 0.., trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Resolve the Phase 3 consent of a decomposition without asking a human,
    /// only when every action routes to proceed. Flags: `--file <json>`
    /// (default stdin), `--journal-dir <dir>`, `--dry-run`. stdout
    /// `{"agreement":"resolved"}` exit 0 (one `auto` row journaled; `--dry-run`
    /// adds `"dry_run":true`) / `{"agreement":"ask"}` exit 2 /
    /// `{"agreement":"block"}` exit 3 (reason on stderr); unknown flag exit 1.
    /// Independent of `state autonomy-check`.
    Agree {
        #[arg(num_args = 0.., trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

/// Dispatch a flattened `policy route|agree` call.
pub fn run(c: Cmd, default_dir: &Path) -> ! {
    match c {
        Cmd::Route { args } => run_route(&args, default_dir),
        Cmd::Agree { args } => run_agree(&args, default_dir),
    }
}

#[derive(Parser)]
#[command(name = "route")]
struct RouteArgs {
    /// A command the action will run (repeatable). Declares the commands.
    #[arg(long = "command", conflicts_with = "no_commands")]
    commands: Vec<String>,
    /// Declare that the action runs no commands (a determined empty set).
    #[arg(long)]
    no_commands: bool,
    /// Free-text description of the action (classified as prose).
    #[arg(long, default_value = "")]
    prose: String,
    /// Directory holding `gate-decisions.jsonl` (default: the state dir).
    #[arg(long)]
    journal_dir: Option<PathBuf>,
}

#[derive(Parser)]
#[command(name = "agree")]
struct AgreeArgs {
    /// Decomposition JSON (default: stdin).
    #[arg(long)]
    file: Option<PathBuf>,
    /// Directory holding `gate-decisions.jsonl` (default: the state dir).
    #[arg(long)]
    journal_dir: Option<PathBuf>,
    /// Report the agreement but tell the caller to stop (adds `"dry_run":true`).
    #[arg(long)]
    dry_run: bool,
}

fn now() -> i64 {
    crate::state::now_secs()
}

fn journal_confirm(dir: &Path, question: String, policy: &str) {
    gatelog::append_decision(
        dir,
        &GateDecision {
            question,
            options: vec!["AI が進める".to_string(), "人間が確認する".to_string()],
            recommend_index: 1,
            chosen: String::new(),
            policy: policy.to_string(),
            created_at: now(),
        },
    );
}

/// `condukt policy route`. Exit 0 proceed / 2 confirm / 1 invalid call.
pub fn run_route(args: &[String], default_dir: &Path) -> ! {
    let a: RouteArgs = parse_or_exit1("route", args);
    let commands: Option<Vec<String>> = if a.no_commands || !a.commands.is_empty() {
        Some(a.commands.clone())
    } else {
        None
    };
    let d = classify_change(
        &a.prose,
        commands.as_deref(),
        &[],
        "",
        &SensitiveConfig::default(),
    );
    let why = match &d {
        Determination::Known(r) => format!("risk={:?} reversible={}", r.risk, r.reversible),
        Determination::Undetermined(u) => format!("undetermined: {}", u.as_str()),
    };
    match route(d) {
        Route::Proceed => {
            println!("{{\"route\":\"proceed\"}}");
            std::process::exit(0);
        }
        Route::Confirm => {
            let dir = a.journal_dir.unwrap_or_else(|| default_dir.to_path_buf());
            journal_confirm(
                &dir,
                format!("route: confirm required ({why}); prose={:?}", a.prose),
                "escalate",
            );
            println!("{{\"route\":\"confirm\"}}");
            std::process::exit(2);
        }
    }
}

/// Outcome of evaluating a decomposition's actions.
#[derive(Debug, PartialEq, Eq)]
pub enum Agreement {
    /// Every action routes to Proceed.
    Resolved,
    /// At least one action is irreversible/undetermined (or there are none).
    Ask(String),
    /// At least one action `requires_gate()` (High + irreversible).
    Block(String),
}

/// Pure evaluation. Block (derived from `requires_gate()`) is decided before
/// route and dominates; then any non-Proceed route asks; an empty task list
/// asks (an empty set is not a pass).
pub fn evaluate(dec: &Decomposition) -> Agreement {
    if dec.tasks.is_empty() {
        return Agreement::Ask("the decomposition declares no actions".to_string());
    }
    let sensitive = SensitiveConfig::default();
    let mut block: Vec<String> = Vec::new();
    let mut ask: Vec<String> = Vec::new();
    for t in &dec.tasks {
        let commands = schedule::task_commands(t);
        let d: Determination<RiskAssessment> = classify_change(
            &schedule::task_action_text(t),
            commands.as_deref(),
            &t.touched_files,
            "",
            &sensitive,
        );
        if let Determination::Known(a) = &d {
            if a.requires_gate() {
                block.push(format!(
                    "task '{}': high-risk irreversible action (risk={:?})",
                    t.id, a.risk
                ));
                continue;
            }
        }
        // A Gated task is "never auto-run" (model.rs): even when the classifier
        // finds nothing, a human must see it (block above still dominates).
        if t.class == crate::model::Class::Gated {
            ask.push(format!(
                "task '{}': class gated requires a human gate",
                t.id
            ));
            continue;
        }
        let why = match &d {
            Determination::Known(a) => format!("irreversible (risk={:?})", a.risk),
            Determination::Undetermined(u) => format!("risk undetermined: {}", u.as_str()),
        };
        if route(d) == Route::Confirm {
            ask.push(format!("task '{}': {why}", t.id));
        }
    }
    if !block.is_empty() {
        block.extend(ask);
        return Agreement::Block(block.join("; "));
    }
    if !ask.is_empty() {
        return Agreement::Ask(ask.join("; "));
    }
    Agreement::Resolved
}

/// `condukt policy agree`. Exit 0 resolved / 2 ask / 3 block / 1 invalid call.
pub fn run_agree(args: &[String], default_dir: &Path) -> ! {
    let a: AgreeArgs = parse_or_exit1("agree", args);
    let dir = a.journal_dir.unwrap_or_else(|| default_dir.to_path_buf());
    let raw = match &a.file {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("reading {}: {e}", p.display())),
        None => crate::read_stdin_input().map_err(|e| format!("reading stdin: {e}")),
    };
    let outcome = match raw {
        Err(e) => Agreement::Ask(format!("decomposition unreadable ({e})")),
        Ok(text) => match serde_json::from_str::<Decomposition>(&text) {
            Err(e) => Agreement::Ask(format!("decomposition unparsable ({e})")),
            Ok(dec) => evaluate(&dec),
        },
    };
    match outcome {
        Agreement::Resolved => {
            const QUESTION: &str = "この schedule で実装に進む?";
            const PROCEED: &str = "この計画で進む";
            // --dry-run tells the caller to stop, so no approval is acted on:
            // journaling an auto row would let overwatch count a phantom approval.
            if a.dry_run {
                println!("{{\"agreement\":\"resolved\",\"dry_run\":true}}");
                std::process::exit(0);
            }
            let before = gatelog::load_decisions(&dir).len();
            gatelog::append_decision(
                &dir,
                &GateDecision {
                    question: QUESTION.to_string(),
                    options: vec![PROCEED.to_string(), "計画を見直す".to_string()],
                    recommend_index: 0,
                    chosen: PROCEED.to_string(),
                    policy: "auto".to_string(),
                    created_at: now(),
                },
            );
            // An auto decision that is not on the audit trail never happened:
            // if the row did not land, hand the question to a human.
            if gatelog::load_decisions(&dir).len() != before + 1 {
                eprintln!("agree: the auto decision could not be journaled; asking instead");
                println!("{{\"agreement\":\"ask\"}}");
                std::process::exit(2);
            }
            println!("{{\"agreement\":\"resolved\"}}");
            std::process::exit(0);
        }
        Agreement::Ask(why) => {
            eprintln!("agree: ask: {why}");
            if !a.dry_run {
                journal_confirm(&dir, format!("agree: ask ({why})"), "escalate");
            }
            println!("{{\"agreement\":\"ask\"}}");
            std::process::exit(2);
        }
        Agreement::Block(why) => {
            eprintln!("agree: block: {why}");
            if !a.dry_run {
                journal_confirm(&dir, format!("agree: block ({why})"), "block");
            }
            println!("{{\"agreement\":\"block\"}}");
            std::process::exit(3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(json: &str) -> Decomposition {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn empty_declared_commands_resolve() {
        let d = dec(r#"{"goal":"g","tasks":[{"id":"a","commands":[]}]}"#);
        assert_eq!(evaluate(&d), Agreement::Resolved);
    }

    #[test]
    fn empty_task_list_asks() {
        let d = dec(r#"{"goal":"g","tasks":[]}"#);
        assert!(matches!(evaluate(&d), Agreement::Ask(_)));
    }

    #[test]
    fn push_blocks_and_undeclared_asks() {
        let b = dec(r#"{"goal":"g","tasks":[{"id":"a","commands":["git push origin main"]}]}"#);
        assert!(matches!(evaluate(&b), Agreement::Block(_)));
        let u = dec(r#"{"goal":"g","tasks":[{"id":"a"}]}"#);
        assert!(matches!(evaluate(&u), Agreement::Ask(_)));
    }
}
