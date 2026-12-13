mod config;
mod draft;
mod goal_link;
mod hypothesis;
mod install;
mod lock;
mod store;

mod hooks {
    pub mod session_start;
}

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use crate::hypothesis::{Criterion, Evidence, Risk};

/// Parse a `--measurement "metric=value"` argument into `(metric, value)`.
fn parse_measurement(s: &str) -> Result<(String, f64)> {
    let (metric, value) = s
        .split_once('=')
        .with_context(|| format!("measurement must be \"<metric>=<value>\": {s:?}"))?;
    let metric = metric.trim();
    if metric.is_empty() {
        anyhow::bail!("measurement is missing a metric name: {s:?}");
    }
    let value: f64 = value
        .trim()
        .parse()
        .with_context(|| format!("measurement value is not a number: {s:?}"))?;
    Ok((metric.to_string(), value))
}

/// Fold the two scope flags for one surface into the three answers
/// `ScopeDraft` distinguishes: `None` (never asked), `Some(vec![])` (asked,
/// answered "nothing"), `Some(paths)` (answered).
///
/// The two flags contradicting each other is refused rather than resolved by
/// precedence: picking a winner would silently record an answer the operator did
/// not give.
fn scope_answer(
    paths: &[String],
    answered_none: bool,
    surface: &str,
) -> Result<Option<Vec<String>>> {
    if answered_none && !paths.is_empty() {
        anyhow::bail!(
            "--no-{surface}-paths contradicts --{surface}-path; say either that this \
             task touches nothing on the {surface} side or which paths it touches, \
             not both"
        );
    }
    if !paths.is_empty() {
        return Ok(Some(paths.to_vec()));
    }
    if answered_none {
        return Ok(Some(Vec::new()));
    }
    Ok(None)
}

#[derive(Parser)]
#[command(name = "hypothesis", about = "PDO hypothesis lifecycle management")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add a new hypothesis
    Add {
        text: String,
        #[arg(long)]
        goal: Option<String>,
        /// Pre-registered success criterion, e.g. --success "activation >= 0.4"
        #[arg(long)]
        success: Option<String>,
        /// Pre-registered kill criterion, e.g. --kill "activation <= 0.2"
        #[arg(long)]
        kill: Option<String>,
        /// Discovery confidence (verification priority; higher = validated
        /// sooner). Omit to use the default (0.5).
        #[arg(long)]
        confidence: Option<f64>,
        /// Command that measures this hypothesis (stored verbatim; never
        /// empty).
        #[arg(long)]
        measure_cmd: Option<String>,
    },
    /// Interrogate an ambiguous task text: list what is still unresolved
    /// (scope, success/kill criteria, goal link) and record the hypothesis only
    /// once nothing is left open. While anything is open nothing is written.
    Draft {
        text: String,
        #[arg(long)]
        goal: Option<String>,
        /// Pre-registered success criterion, e.g. --success "activation >= 0.4"
        #[arg(long)]
        success: Option<String>,
        /// Pre-registered kill criterion, e.g. --kill "activation <= 0.2"
        #[arg(long)]
        kill: Option<String>,
        /// A path this task will write. Repeatable.
        #[arg(long = "write-path", value_name = "PATH")]
        write_path: Vec<String>,
        /// Answer the write-surface question with "nothing". Deliberately
        /// separate from simply omitting `--write-path`, which means the question
        /// was never asked: `draft` refuses both, but names which one happened
        /// (`scope:write_paths_empty` vs `scope:write_paths_unasked`) so the
        /// operator is told whether they were silent or wrong.
        #[arg(long)]
        no_write_paths: bool,
        /// A path this task will read. Repeatable.
        #[arg(long = "read-path", value_name = "PATH")]
        read_path: Vec<String>,
        /// Answer the read-surface question with "nothing". Unlike the write
        /// side this is *accepted*: reading nothing is a determinable answer.
        #[arg(long)]
        no_read_paths: bool,
    },
    /// Mark a hypothesis as validated
    Validate {
        id: String,
        #[arg(long)]
        evidence: Vec<String>,
        /// Measured metric value, e.g. --measurement "activation=0.45". Required
        /// (and checked) when the hypothesis pre-registered a success criterion.
        #[arg(long)]
        measurement: Vec<String>,
        #[arg(long)]
        run: Option<String>,
    },
    /// Attach an assumption the hypothesis rests on (for RAT de-risking)
    Assume {
        id: String,
        #[arg(long)]
        text: String,
        /// Damage if false: low | medium | high
        #[arg(long)]
        risk: String,
        /// Evidence strength so far: strong | weak | none
        #[arg(long)]
        evidence: String,
    },
    /// Print the riskiest untested assumption (the leap of faith to de-risk first)
    Rat { id: String },
    /// Mark the assumption at <index> as tested (e.g. after a RAT)
    Tested { id: String, index: usize },
    /// Mark a hypothesis as awaiting measurement (deliverable shipped, not yet measured)
    AwaitMeasurement {
        id: String,
        #[arg(long)]
        run: Option<String>,
    },
    /// Run the saved measure command and judge it against the pre-registered
    /// criteria. Exit 0 = verdict reached (validated / rejected), 1 = neither
    /// criterion met (stays awaiting-measurement), 2 = undeterminable (state
    /// untouched).
    Measure { id: String },
    /// Mark a hypothesis as rejected
    Reject {
        id: String,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        run: Option<String>,
    },
    /// Set a hypothesis's discovery confidence (verification priority)
    Confidence { id: String, value: f64 },
    /// List hypotheses
    List {
        /// Filter by lifecycle status: open | awaiting-measurement | validated |
        /// rejected. Omit to list all. An unrecognised value is rejected with a
        /// non-zero exit (it used to match nothing and exit 0, which was
        /// indistinguishable from "no hypotheses have that valid status").
        #[arg(
            long,
            value_name = "open|awaiting-measurement|validated|rejected",
            value_parser = ["open", "awaiting-measurement", "validated", "rejected"]
        )]
        status: Option<String>,
        /// Emit a JSON array instead of the plain-text listing. Each element
        /// has a `status` field using the same hyphenated vocabulary as
        /// `--status` (open|awaiting-measurement|validated|rejected), not
        /// serde's default snake_case rendering of `Status`.
        #[arg(long)]
        json: bool,
    },
    /// Shipped-vs-measured PDO health metrics (shipped/validated/rejected/
    /// awaiting counts + average measurement delay in days), as one JSON object
    Stats,
    /// Install SessionStart hook
    Install {
        #[arg(long)]
        dry_run: bool,
    },
    /// Uninstall SessionStart hook
    Uninstall,
    /// Run as SessionStart hook (internal)
    SessionStart,
}

/// Result of judging a measurement against the pre-registered criteria.
enum Judged {
    Success(String, f64, Criterion),
    Kill(String, f64, Criterion),
    Neither(String, f64),
}

/// Run the saved measure command and judge it. Every case that cannot be
/// determined (missing record/command/criteria, spawn failure, non-zero or
/// signalled exit, unparseable last line, metric mismatch, non-finite value,
/// contradictory criteria) is an `Err` with a reason; the caller exits 2
/// without writing the store.
fn measure_outcome(st: &store::Store, id: &str) -> std::result::Result<Judged, String> {
    let h = st
        .all()
        .iter()
        .find(|h| h.id == id)
        .ok_or_else(|| format!("hypothesis not found: {id}"))?;
    if !h.status.is_awaiting_measurement() {
        return Err(format!("status is {}, not awaiting-measurement", h.status));
    }
    let cmd = h
        .measure_cmd
        .as_deref()
        .filter(|c| !c.trim().is_empty())
        .ok_or("no measure_cmd saved on the record")?;
    let success = h
        .success_criterion
        .clone()
        .ok_or("no pre-registered success criterion")?;
    let kill = h.kill_criterion.clone();
    if let Some(k) = &kill {
        if k.metric != success.metric {
            return Err(format!(
                "success metric {:?} and kill metric {:?} differ; cannot judge one measurement",
                success.metric, k.metric
            ));
        }
    }
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("could not run measure_cmd: {e}"))?;
    match out.status.code() {
        Some(0) => {}
        Some(c) => return Err(format!("measure_cmd exited with status {c}")),
        None => return Err("measure_cmd was terminated by a signal".to_string()),
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout
        .trim_end()
        .lines()
        .next_back()
        .ok_or("measure_cmd produced no output")?;
    let (metric, value) = last
        .split_once('=')
        .ok_or_else(|| format!("last output line is not metric=value: {last:?}"))?;
    let metric = metric.trim();
    let value: f64 = value
        .trim()
        .parse()
        .map_err(|_| format!("value is not a number in last line: {last:?}"))?;
    if !value.is_finite() {
        return Err(format!("value is not finite in last line: {last:?}"));
    }
    if metric != success.metric {
        return Err(format!(
            "measured metric {metric:?} does not match the registered metric {:?}",
            success.metric
        ));
    }
    let succ = success.satisfied_by(value);
    let killed = kill.as_ref().is_some_and(|k| k.satisfied_by(value));
    match (succ, killed) {
        (true, true) => Err(format!(
            "{metric}={value} satisfies both success and kill criteria (contradictory)"
        )),
        (true, false) => Ok(Judged::Success(metric.to_string(), value, success)),
        (false, true) => match kill {
            Some(k) => Ok(Judged::Kill(metric.to_string(), value, k)),
            None => Err("internal: kill hit without kill criterion".to_string()),
        },
        (false, false) => Ok(Judged::Neither(metric.to_string(), value)),
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let cfg = config::Config::load()?;

    match cli.command {
        Command::Add {
            text,
            goal,
            success,
            kill,
            confidence,
            measure_cmd,
        } => {
            let success = success.as_deref().map(Criterion::parse).transpose()?;
            let kill = kill.as_deref().map(Criterion::parse).transpose()?;
            // Refuse a blank command before anything is written.
            if measure_cmd.as_deref().is_some_and(|c| c.trim().is_empty()) {
                anyhow::bail!("--measure-cmd must not be empty");
            }
            let mut st = store::Store::load(&cfg)?;
            let id = st.add_with_criteria(text, goal, success, kill)?;
            if let Some(c) = measure_cmd.as_deref() {
                st.set_measure_cmd(&id, c)?;
            }
            // Default confidence (0.5) is set by `new()`; only override when given.
            if let Some(c) = confidence {
                st.set_confidence(&id, c)?;
            }
            println!("{id}");
        }
        Command::Draft {
            text,
            goal,
            success,
            kill,
            write_path,
            no_write_paths,
            read_path,
            no_read_paths,
        } => {
            let write_paths = scope_answer(&write_path, no_write_paths, "write")?;
            let read_paths = scope_answer(&read_path, no_read_paths, "read")?;
            let success = success.as_deref().map(Criterion::parse).transpose()?;
            let kill = kill.as_deref().map(Criterion::parse).transpose()?;
            draft::run(
                &cfg,
                draft::DraftArgs {
                    text,
                    goal,
                    success,
                    kill,
                    write_paths,
                    read_paths,
                },
            )?;
        }
        Command::Validate {
            id,
            evidence,
            measurement,
            run,
        } => {
            let measurements = measurement
                .iter()
                .map(|m| parse_measurement(m))
                .collect::<Result<Vec<_>>>()?;
            let mut st = store::Store::load(&cfg)?;
            st.validate_with_measurements(&id, evidence, measurements, run)?;
        }
        Command::Assume {
            id,
            text,
            risk,
            evidence,
        } => {
            let risk = Risk::parse(&risk)?;
            let evidence = Evidence::parse(&evidence)?;
            let mut st = store::Store::load(&cfg)?;
            st.add_assumption(&id, text, risk, evidence)?;
            println!("{id} assumption recorded");
        }
        Command::Rat { id } => {
            let st = store::Store::load(&cfg)?;
            let h = st
                .all()
                .iter()
                .find(|h| h.id == id)
                .ok_or_else(|| anyhow::anyhow!("hypothesis not found: {id}"))?;
            // The riskiest untested leap of faith, if any. Prints
            // "<index>\t<assumption>" so flow can target it and later mark it
            // tested; prints nothing (exit 0) when the bet is already de-risked.
            if let Some(rat) = h.riskiest_assumption() {
                let index = h
                    .assumptions
                    .iter()
                    .position(|a| std::ptr::eq(a, rat))
                    .unwrap_or(0);
                println!("{index}\t{rat}");
            }
        }
        Command::Tested { id, index } => {
            let mut st = store::Store::load(&cfg)?;
            st.mark_assumption_tested(&id, index)?;
            println!("{id} assumption {index} marked tested");
        }
        Command::Confidence { id, value } => {
            let mut st = store::Store::load(&cfg)?;
            st.set_confidence(&id, value)?;
            println!("{id} confidence set to {value}");
        }
        Command::AwaitMeasurement { id, run } => {
            let mut st = store::Store::load(&cfg)?;
            st.mark_awaiting_measurement(&id, run)?;
            println!("{id} awaiting-measurement (shipped; run validate/reject after measuring)");
        }
        Command::Measure { id } => {
            let mut st = store::Store::load(&cfg)?;
            match measure_outcome(&st, &id) {
                Err(why) => {
                    eprintln!("hypothesis: measure undeterminable for {id}: {why}");
                    std::process::exit(2);
                }
                Ok(Judged::Success(metric, value, crit)) => {
                    let ev = format!("measured {metric}={value} (success criterion: {crit})");
                    st.validate_with_measurements(&id, vec![ev], vec![(metric, value)], None)?;
                    println!("{id} validated");
                }
                Ok(Judged::Kill(metric, value, crit)) => {
                    let why = format!("measured {metric}={value} hit kill criterion: {crit}");
                    st.reject(&id, Some(why), None)?;
                    println!("{id} rejected");
                }
                Ok(Judged::Neither(metric, value)) => {
                    eprintln!(
                        "hypothesis: {id} measured {metric}={value}: neither success nor kill criterion met; stays awaiting-measurement"
                    );
                    std::process::exit(1);
                }
            }
        }
        Command::Reject { id, reason, run } => {
            let mut st = store::Store::load(&cfg)?;
            st.reject(&id, reason, run)?;
        }
        Command::Stats => {
            let st = store::Store::load(&cfg)?;
            println!("{}", serde_json::to_string(&st.stats())?);
        }
        Command::List { status, json } => {
            let st = store::Store::load(&cfg)?;
            if json {
                let items: Vec<_> = st
                    .list(status.as_deref())
                    .into_iter()
                    .map(|h| {
                        serde_json::json!({
                            "id": h.id,
                            // Hyphenated Display string (e.g. "awaiting-measurement"),
                            // not serde's snake_case rendering of `Status`
                            // (which would emit "awaiting_measurement" with an
                            // underscore) — consumers like overwatch's
                            // bucket_hypotheses() match on this exact vocabulary.
                            "status": h.status.to_string(),
                            "text": h.text,
                            "confidence": h.confidence,
                            "run": h.condukt_run,
                            "measure_cmd": h.measure_cmd,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string(&items)?);
                return Ok(());
            }
            for h in st.list(status.as_deref()) {
                let run_info = h
                    .condukt_run
                    .as_deref()
                    .map(|r| format!(" (run: {})", r))
                    .unwrap_or_default();
                let crit_info = match (&h.success_criterion, &h.kill_criterion) {
                    (None, None) => String::new(),
                    (s, k) => {
                        let mut parts = Vec::new();
                        if let Some(s) = s {
                            parts.push(format!("success: {s}"));
                        }
                        if let Some(k) = k {
                            parts.push(format!("kill: {k}"));
                        }
                        format!(" [{}]", parts.join(", "))
                    }
                };
                let rat_info = h
                    .riskiest_assumption()
                    .map(|a| format!(" [RAT: {}]", a.text))
                    .unwrap_or_default();
                // Whether this bet's blast radius was ever stated. Rendered in
                // BOTH directions on purpose: an omitted marker for the
                // no-declared-scope case would read as "nothing to report here",
                // and "nobody declared what this touches" is precisely what a
                // reader needs to see. There is no arm that substitutes an empty
                // declaration for the undetermined one.
                let scope_info = match h.declared_scope().require() {
                    harness_core::verdict::Required::Determined(scope) => format!(
                        " [scope: {}w/{}r]",
                        scope.write_paths().len(),
                        scope.read_paths().len()
                    ),
                    harness_core::verdict::Required::Blocked(_) => {
                        " [scope: undeclared]".to_string()
                    }
                };
                println!(
                    "[{}] (conf {:.2}) {} — {}{}{}{}{}",
                    h.status, h.confidence, h.id, h.text, crit_info, scope_info, rat_info, run_info
                );
            }
        }
        Command::Install { dry_run } => {
            install::install(dry_run)?;
        }
        Command::Uninstall => {
            install::uninstall()?;
        }
        Command::SessionStart => {
            harness_core::hook::run_hook(|| {
                if let Some(ctx) = hooks::session_start::run() {
                    println!(
                        "{}",
                        serde_json::json!({
                            "hookSpecificOutput": {
                                "hookEventName": "SessionStart",
                                "additionalContext": ctx
                            }
                        })
                    );
                }
            });
        }
    }

    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("hypothesis: {e:#}");
        std::process::exit(1);
    }
}
