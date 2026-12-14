//! N4 (spec `docs/specs/fde-n456.toml` R1, A1-A3): the `[env]` table of
//! `<state_dir>/targets/<key>/target.toml`, run by `fde evidence red|green|pass`
//! before the CMD.
//!
//! ```toml
//! [env]
//! reset = "..."            # optional, run first
//! up = "..."               # optional
//! ready = "..."            # optional, retried until it exits 0
//! ready_retries = 30       # max NUMBER OF ready ATTEMPTS, >= 1
//! ready_interval_secs = 2  # pause between failed ready attempts
//! timeout_secs = 300       # upper bound of EACH command, >= 1
//! ```
//!
//! Order: reset, up, ready. Every command is a `sh -c` string run in the
//! target root **outside** the confinement (A2: docker etc. cannot run inside
//! bwrap). A parse failure, a wrongly typed value, an unknown key,
//! `ready_retries < 1`, a non-zero exit, a signal, a spawn failure, a timeout
//! (the process group is killed by `boundary::run_with_timeout`) or exhausted
//! ready retries is a refusal ([`Refusal`]): the caller prints
//! `fde: env-not-ready:` and exits 2 without running the CMD or recording any
//! evidence. A missing `target.toml` or a missing `[env]` is the only "no env"
//! case.
//!
//! The fact that an env ran is kept in `<state>/targets/<key>/env-runs.json`
//! (a file of its own: the evidence ledger's schema is untouched) and shown by
//! `fde report` in its own `env` section with the integrity disclaimer.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use harness_core::boundary;
use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};

use crate::delegate::CONFIG_FILE;
use crate::state;

/// Fixed stderr prefix of every env refusal.
pub const PREFIX: &str = "fde: env-not-ready:";
/// File (next to the ledger) recording env executions.
pub const RUNS_FILE: &str = "env-runs.json";
/// The recorded confinement of env commands.
pub const OUTSIDE: &str = "閉じ込めの外で実行";
/// Printed by `fde report` whenever an env execution is recorded.
pub const DISCLAIMER: &str =
    "閉じ込めの外の書き込みは fde の state dir にも届きうるため、ledger の完全性は fde が保証しない";

const DEFAULT_RETRIES: u64 = 30;
const DEFAULT_INTERVAL_SECS: u64 = 2;
const DEFAULT_TIMEOUT_SECS: u64 = 300;

/// Why the env is not ready (the text after [`PREFIX`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

/// A parsed `[env]` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvConfig {
    reset: Option<String>,
    up: Option<String>,
    ready: Option<String>,
    ready_retries: u64,
    ready_interval: Duration,
    timeout: Duration,
}

impl EnvConfig {
    fn has_commands(&self) -> bool {
        self.reset.is_some() || self.up.is_some() || self.ready.is_some()
    }
}

fn command_field(t: &toml::Table, key: &str) -> Result<Option<String>, Refusal> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
        Some(toml::Value::String(_)) => Err(Refusal(format!("[env].{key} is an empty command"))),
        Some(v) => Err(Refusal(format!(
            "[env].{key} must be a string, found {}",
            v.type_str()
        ))),
    }
}

fn uint_field(t: &toml::Table, key: &str, default: u64, min: u64) -> Result<u64, Refusal> {
    match t.get(key) {
        None => Ok(default),
        Some(toml::Value::Integer(i)) => match u64::try_from(*i) {
            Ok(n) if n >= min => Ok(n),
            _ => Err(Refusal(format!("[env].{key} = {i} must be >= {min}"))),
        },
        Some(v) => Err(Refusal(format!(
            "[env].{key} must be an integer, found {}",
            v.type_str()
        ))),
    }
}

/// Parse `target.toml` text. `Ok(None)` only when there is no `[env]` table.
pub fn parse(text: &str) -> Result<Option<EnvConfig>, Refusal> {
    let table: toml::Table = text
        .parse()
        .map_err(|e| Refusal(format!("{CONFIG_FILE} is not valid TOML: {e}")))?;
    let env = match table.get("env") {
        None => return Ok(None),
        Some(toml::Value::Table(t)) => t,
        Some(v) => {
            return Err(Refusal(format!(
                "[env] must be a table, found {}",
                v.type_str()
            )))
        }
    };
    const KNOWN: [&str; 7] = [
        "allow_delegated", // checked by `sandbox_cfg` (a boolean), not here
        "up",
        "ready",
        "reset",
        "ready_retries",
        "ready_interval_secs",
        "timeout_secs",
    ];
    if let Some(k) = env.keys().find(|k| !KNOWN.contains(&k.as_str())) {
        return Err(Refusal(format!("[env] has an unknown key {k:?}")));
    }
    Ok(Some(EnvConfig {
        reset: command_field(env, "reset")?,
        up: command_field(env, "up")?,
        ready: command_field(env, "ready")?,
        ready_retries: uint_field(env, "ready_retries", DEFAULT_RETRIES, 1)?,
        ready_interval: Duration::from_secs(uint_field(
            env,
            "ready_interval_secs",
            DEFAULT_INTERVAL_SECS,
            0,
        )?),
        timeout: Duration::from_secs(uint_field(env, "timeout_secs", DEFAULT_TIMEOUT_SECS, 1)?),
    }))
}

/// Read the `[env]` of the target's `target.toml`. A missing file is "no env";
/// any other read error is a refusal (never silently "no env").
pub fn load(state_dir: &Path, state_key: &str) -> Result<Option<EnvConfig>, Refusal> {
    let path = crate::delegate::config_path(state_dir, state_key);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes)
                .map_err(|e| Refusal(format!("{} is not UTF-8: {e}", path.display())))?;
            parse(&text)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Refusal(format!("cannot read {}: {e}", path.display()))),
    }
}

fn run_one(phase: &str, cmd: &str, root: &Path, timeout: Duration) -> Result<(), Refusal> {
    let mut c = Command::new("sh");
    c.arg("-c").arg(cmd).current_dir(root);
    match boundary::run_with_timeout(&mut c, timeout) {
        Determination::Known(out) if out.code() == 0 => Ok(()),
        Determination::Known(out) => {
            let tail: String = out.stderr().chars().take(400).collect();
            Err(Refusal(format!(
                "env.{phase} {cmd:?} exited {}; stderr: {}",
                out.code(),
                if tail.is_empty() { "<empty>" } else { &tail }
            )))
        }
        Determination::Undetermined(why) => Err(Refusal(format!(
            "env.{phase} {cmd:?} did not run to a conclusion (spawn failure, signal or over the \
             {}s limit): {}",
            timeout.as_secs(),
            why.as_str()
        ))),
    }
}

/// Run reset, up, ready (retried) of `cfg` in `root`.
pub fn run(cfg: &EnvConfig, root: &Path) -> Result<(), Refusal> {
    if let Some(c) = &cfg.reset {
        run_one("reset", c, root, cfg.timeout)?;
    }
    if let Some(c) = &cfg.up {
        run_one("up", c, root, cfg.timeout)?;
    }
    if let Some(c) = &cfg.ready {
        let mut last = Refusal(String::new());
        for attempt in 1..=cfg.ready_retries {
            match run_one("ready", c, root, cfg.timeout) {
                Ok(()) => return Ok(()),
                Err(r) => last = r,
            }
            if attempt < cfg.ready_retries {
                std::thread::sleep(cfg.ready_interval);
            }
        }
        return Err(Refusal(format!(
            "env.ready did not succeed in {} attempt(s); last: {}",
            cfg.ready_retries, last.0
        )));
    }
    Ok(())
}

/// One recorded env command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunCommand {
    /// `reset` / `up` / `ready`.
    pub phase: String,
    /// The command string, verbatim.
    pub cmd: String,
}

/// One recorded env execution (one evidence invocation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// `red` / `green` / `pass`.
    pub kind: String,
    /// The requirement id.
    pub req: String,
    /// The commands that ran, in order.
    pub commands: Vec<RunCommand>,
    /// Always [`OUTSIDE`].
    pub confinement: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunsFile {
    schema: u32,
    runs: Vec<RunRecord>,
}

fn runs_path(state_dir: &Path, state_key: &str) -> PathBuf {
    state::target_dir(state_dir, state_key).join(RUNS_FILE)
}

fn read_runs(path: &Path) -> Determination<Vec<RunRecord>> {
    match state::read_json::<RunsFile>(path) {
        Determination::Known(None) => Determination::known(Vec::new()),
        Determination::Known(Some(f)) if f.schema == 1 => Determination::known(f.runs),
        Determination::Known(Some(f)) => Determination::undetermined(format!(
            "{} has unknown schema {}{}",
            path.display(),
            f.schema,
            // The schema this fde reads is the literal `1` of the arm above.
            crate::schema_hint::newer_schema_hint(u64::from(f.schema), 1)
        )),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Append a record of the env run that just succeeded.
pub fn record_run(
    cfg: &EnvConfig,
    kind: &str,
    req: &str,
    state_dir: &Path,
    state_key: &str,
) -> Determination<()> {
    let path = runs_path(state_dir, state_key);
    let mut runs = match read_runs(&path) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let commands = [
        ("reset", &cfg.reset),
        ("up", &cfg.up),
        ("ready", &cfg.ready),
    ]
    .into_iter()
    .filter_map(|(p, c)| {
        c.as_ref().map(|c| RunCommand {
            phase: p.to_owned(),
            cmd: c.clone(),
        })
    })
    .collect();
    runs.push(RunRecord {
        kind: kind.to_owned(),
        req: req.to_owned(),
        commands,
        confinement: OUTSIDE.to_owned(),
    });
    state::write_json_atomic(&path, &RunsFile { schema: 1, runs })
}

/// Run the env of the target (if any) before an evidence CMD and record it.
/// `Ok(())` also when there is no `[env]` (or one without commands).
pub fn before_cmd(
    kind: &str,
    req: &str,
    root: &Path,
    state_dir: &Path,
    state_key: &str,
) -> Result<(), Refusal> {
    let Some(cfg) = load(state_dir, state_key)? else {
        return Ok(());
    };
    if !cfg.has_commands() {
        return Ok(());
    }
    run(&cfg, root)?;
    match record_run(&cfg, kind, req, state_dir, state_key) {
        Determination::Known(()) => Ok(()),
        Determination::Undetermined(why) => Err(Refusal(format!(
            "the env ran but its execution could not be recorded: {}",
            why.as_str()
        ))),
    }
}

/// The `env` section of `fde report`: empty when no env ran; `Undetermined`
/// when the record is unreadable (an unreadable record is not "no env").
pub fn report_section(state_dir: &Path, state_key: &str) -> Determination<String> {
    let runs = match read_runs(&runs_path(state_dir, state_key)) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if runs.is_empty() {
        return Determination::known(String::new());
    }
    let mut s = format!("env: {} execution(s), {OUTSIDE}\n", runs.len());
    for r in &runs {
        for c in &r.commands {
            s.push_str(&format!(
                "  {} {} env.{}: {} ({})\n",
                r.kind, r.req, c.phase, c.cmd, r.confinement
            ));
        }
    }
    s.push_str(&format!("  {DISCLAIMER}\n"));
    Determination::known(s)
}
