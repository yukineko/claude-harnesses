//! Runtime configuration: defaults <- ~/.condukt/config.toml <- the shared
//! autonomy switch file <- environment.
//!
//! `autonomous` is the one field with a layer between the file and the
//! environment: the durable cross-plugin switch (`harness_core::autonomy`),
//! which ctxrot and autoflow read from the same place. Its precedence — env
//! beats the switch file, which beats config.toml, which defaults to off —
//! lives in `harness_core::autonomy::read`, so condukt, ctxrot and autoflow
//! cannot drift apart on the order.
//!
//! Everything is generic and project-agnostic. The AEGIS-specific notion of
//! "never parallelize these shared files" lives entirely in `shared_globs`, so
//! a user configures it per project rather than us hardcoding model.py/glossary.

use serde::Deserialize;
use std::path::PathBuf;

/// Locate a sibling harness plugin's executable via
/// [`harness_core::plugin_bin::resolve`] (plugin cache first, `$PATH` second),
/// never by bare name: a hook-spawned process does not inherit the plugin
/// `bin/` dirs on `$PATH` (backlog abba6f0d). "Not installed" and "could not
/// look" are both `Err` with distinct reasons — neither is ever a path to
/// spawn, so a caller that maps `Err` to a failure stays fail-closed (§3).
pub fn plugin_exe(name: &str) -> Result<PathBuf, String> {
    use harness_core::verdict::Determination;
    match harness_core::plugin_bin::resolve(name) {
        Determination::Known(Some(p)) => Ok(p),
        Determination::Known(None) => Err(format!(
            "`{name}` is not installed (not in the plugin cache, not on $PATH)"
        )),
        Determination::Undetermined(why) => {
            Err(format!("could not locate `{name}`: {}", why.as_str()))
        }
    }
}

// Re-exported so existing `crate::config::expand_tilde` call sites keep working.
pub use harness_core::config::expand_tilde;

pub struct Config {
    /// Where worktrees are created (must be outside the repo).
    pub worktree_base: PathBuf,
    /// Branch to merge completed work back into.
    pub default_branch: String,
    /// Globs that force a touching task to run serially (never in parallel).
    pub shared_globs: Vec<String>,
    /// Hard cap on LIVE worktrees per run, enforced by `condukt worktree create
    /// --run <id>`: it refuses (non-zero exit) when the run already has this many
    /// live worktrees, or when the live count cannot be determined.
    pub max_parallel: usize,
    /// Where run-state files are stored.
    pub state_dir: PathBuf,
    /// Override command for `condukt state test` (None = auto-detect).
    pub test_command: Option<String>,
    /// How many seconds a Running task may be silent before being considered STUCK.
    /// Defaults to 1800 (30 minutes).
    pub stuck_ttl_secs: u64,
    /// Loop feature: command to build artifacts before testing (client/e2e cycles).
    pub build_command: Option<String>,
    /// Loop feature: command to deploy before testing (server/e2e cycles).
    pub deploy_command: Option<String>,
    /// Loop feature: max iterations before the loop gives up. Defaults to 10.
    pub loop_max_iters: usize,
    /// Autonomy mode: when true, the /condukt skill downgrades its human gates
    /// (e.g. the Phase 3 decomposition agreement) to deterministic defaults so the
    /// loop can run with no user approval beyond genuinely-needed information.
    /// Defaults to false (every existing AskUserQuestion still fires — fully
    /// backward compatible). Read by `condukt state autonomy-check`.
    ///
    /// Resolved through `harness_core::autonomy`: the env (`HARNESS_AUTONOMOUS`,
    /// `CONDUKT_AUTONOMOUS`) beats the shared switch file, which beats this
    /// config.toml value, which defaults to off. A switch file that exists but
    /// cannot be read forces it to false and warns on stderr.
    pub autonomous: bool,
    /// WHICH layer decided `autonomous`. Reported by `state autonomy-check
    /// --explain` and `state autonomy-path`; deliberately NOT printed by the
    /// plain `state autonomy-check`, whose stdout bytes are a frozen contract
    /// (`crates/condukt/tests/autonomy_invariant.rs`).
    pub autonomy_source: harness_core::autonomy::Source,
    /// Multi-sample self-consistency (cost guard). When true, `condukt consensus
    /// plan` fans a task out into N candidate implementations, verifies each, and
    /// takes a majority vote. OFF by default: N-sample generation is N× the cost,
    /// so it is opt-in per project (or per high-risk task via `--risk high`).
    /// Read by `condukt consensus plan`. Overridable via `CONDUKT_CONSENSUS`.
    pub consensus_enabled: bool,
    /// Fan-out width when consensus is enabled. Defaults to 3; clamped to a
    /// documented ceiling (`consensus::MAX_SAMPLES`) so it can never run away.
    pub consensus_samples: usize,
    /// Agreement threshold below which a task escalates to opus. Defaults to 0.5.
    pub consensus_threshold: f64,
    /// Adversarial refutation panel (verification-side fan-out; opt-in). When
    /// true, `condukt adversarial plan` convenes N independent skeptics to refute
    /// a completed high-stakes artifact, failing closed. OFF by default (N× the
    /// verify cost). Overridable via `CONDUKT_ADVERSARIAL`. This switch is the
    /// ONLY way to engage the panel: a GATE-crate-touching change is reported
    /// as `high_stakes` but does not force a panel.
    pub adversarial_enabled: bool,
    /// Panel width when engaged. Defaults to 3; clamped to `adversarial::MAX_PANEL`.
    pub adversarial_size: usize,
    /// Effective-voter floor below which the panel fails closed. Defaults to 2.
    pub adversarial_min_voters: usize,
    /// Refute ratio at/above which the panel blocks (inclusive). Defaults to 0.5.
    pub adversarial_block_ratio: f64,
    /// RETIRED and INERT (user ruling 2026-10-03, backlog 5e5cf0a9). This used
    /// to switch the /condukt skill into a single-worktree mode; that mode and
    /// the small-task fast path no longer exist — every task, serial ones
    /// included, runs in its own worktree (CLAUDE.md §8). The field and its
    /// parsing (`single_worktree` in config.toml, `CONDUKT_SINGLE_WORKTREE`) are
    /// kept only so existing configs still parse; the value changes no
    /// behaviour except that `condukt state worktree-mode-check` prints a
    /// stderr notice when it is truthy, so an operator is not left believing
    /// the mode is active.
    pub single_worktree: bool,
    /// Opt-in worker sandboxing. When true, the /condukt skill routes a worker's
    /// build/test commands through the existing docker exec backend
    /// (`verify::launch_in_container`, `--network=none`) instead of running them
    /// directly on the host, adding filesystem + resource isolation. OFF by
    /// default (worker keeps host-direct execution — fully backward compatible).
    /// Read by `condukt sandbox` wiring. Overridable via `CONDUKT_WORKER_SANDBOX`.
    pub worker_sandbox_enabled: bool,
    /// Container image used for sandboxed worker execution (None = the launch
    /// backend's default image). Overridable via `CONDUKT_WORKER_SANDBOX_IMAGE`.
    pub worker_sandbox_image: Option<String>,
    /// `--memory` limit for the sandbox container (e.g. "512m"; None = no cap).
    pub worker_sandbox_memory: Option<String>,
    /// `--cpus` limit for the sandbox container (e.g. "1.5"; None = no cap).
    pub worker_sandbox_cpus: Option<String>,
    /// `--pids-limit` for the sandbox container (e.g. 256; None = no cap).
    pub worker_sandbox_pids_limit: Option<i64>,
}

/// Which test-fix cycle sequence to use for a module type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleCycle {
    /// deploy → test
    Server,
    /// build → test
    Client,
    /// build → deploy → test
    E2e,
}

impl ModuleCycle {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "server" => Some(Self::Server),
            "client" => Some(Self::Client),
            "e2e" => Some(Self::E2e),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Client => "client",
            Self::E2e => "e2e",
        }
    }
}

#[derive(Default, Deserialize)]
struct FileTestConfig {
    command: Option<String>,
}

#[derive(Default, Deserialize)]
struct FileLoopConfig {
    build_command: Option<String>,
    deploy_command: Option<String>,
    max_iters: Option<usize>,
}

#[derive(Default, Deserialize)]
struct FileConsensusConfig {
    enabled: Option<bool>,
    samples: Option<usize>,
    threshold: Option<f64>,
}

#[derive(Default, Deserialize)]
struct FileAdversarialConfig {
    enabled: Option<bool>,
    size: Option<usize>,
    min_voters: Option<usize>,
    block_ratio: Option<f64>,
}

#[derive(Default, Deserialize)]
struct FileWorkerConfig {
    sandbox_enabled: Option<bool>,
    docker_image: Option<String>,
    memory_limit: Option<String>,
    cpus: Option<String>,
    pids_limit: Option<i64>,
}

#[derive(Default, Deserialize)]
struct FileConfig {
    worktree_base: Option<String>,
    default_branch: Option<String>,
    shared_globs: Option<Vec<String>>,
    max_parallel: Option<usize>,
    state_dir: Option<String>,
    test: Option<FileTestConfig>,
    stuck_ttl_secs: Option<u64>,
    autonomous: Option<bool>,
    #[serde(rename = "loop")]
    loop_cfg: Option<FileLoopConfig>,
    consensus: Option<FileConsensusConfig>,
    adversarial: Option<FileAdversarialConfig>,
    single_worktree: Option<bool>,
    worker: Option<FileWorkerConfig>,
}

/// Parse the `CONDUKT_AUTONOMOUS` env override. Accepts common truthy/falsy
/// spellings so the switch can be forced either way from the environment
/// (overriding config.toml). Unrecognized values leave config untouched.
fn parse_autonomous_env(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Default `[loop] max_iters` when config.toml does not set it.
pub const DEFAULT_LOOP_MAX_ITERS: usize = 10;

/// Resolve `[loop] max_iters` strictly from the raw result of reading
/// config.toml, for the `condukt loop` iteration cap.
///
/// The cap must not be guessed: a file that exists but cannot be read or
/// parsed yields `Err`, and the caller refuses the iteration. Only an absent
/// file, or a file that does not mention `max_iters`, resolves to
/// [`DEFAULT_LOOP_MAX_ITERS`]. Same three-way contract as [`Config::load`]
/// (see [`parse_file_config`]).
pub fn resolve_loop_max_iters(read: std::io::Result<String>) -> Result<usize, String> {
    Ok(parse_file_config(read)?
        .and_then(|fc| fc.loop_cfg)
        .and_then(|lc| lc.max_iters)
        .unwrap_or(DEFAULT_LOOP_MAX_ITERS))
}

/// The three-way contract for the raw result of reading config.toml, shared by
/// [`resolve_loop_max_iters`] and [`Config::load`]:
///
/// * absent file (`NotFound`) → `Ok(None)`: nothing configured, defaults apply;
/// * readable and parseable → `Ok(Some(file))`;
/// * exists but unreadable, or unparseable → `Err`: what the user configured
///   cannot be determined, so no caller may substitute the defaults for it.
fn parse_file_config(read: std::io::Result<String>) -> Result<Option<FileConfig>, String> {
    let txt = match read {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("config.toml unreadable: {e}")),
    };
    toml::from_str::<FileConfig>(&txt)
        .map(Some)
        .map_err(|e| format!("config.toml unparseable: {e}"))
}

/// A numeric environment override, three-way like [`parse_file_config`]:
///
/// * unset → `Ok(None)`: the file / built-in value stands;
/// * set and parseable as `T` → `Ok(Some(n))`;
/// * set but not parseable (including the empty string, a negative number
///   for an unsigned `T`, or a non-UTF-8 value) → `Err` naming the variable
///   and its value: the override the user meant is undetermined, and keeping
///   the file / built-in value instead would silently drop it.
fn numeric_env<T>(var: &str) -> Result<Option<T>, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    parse_numeric_env(var, std::env::var(var))
}

/// [`numeric_env`] with the raw `std::env::var` result injected.
fn parse_numeric_env<T>(
    var: &str,
    raw: Result<String, std::env::VarError>,
) -> Result<Option<T>, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match raw {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(v)) => Err(format!(
            "{var}={v:?} is not valid UTF-8, so the override cannot be read; \
             unset it or set it to a non-negative integer"
        )),
        Ok(v) => v.parse::<T>().map(Some).map_err(|e| {
            format!(
                "{var}={v:?} is not a valid non-negative integer ({e}); \
                 unset it or set it to a non-negative integer"
            )
        }),
    }
}

/// [`resolve_loop_max_iters`] applied to `<base_dir>/config.toml`.
pub fn loop_max_iters_strict() -> Result<usize, String> {
    resolve_loop_max_iters(std::fs::read_to_string(base_dir().join("config.toml")))
}

/// `~/.condukt` (falls back to `./.condukt` if there is no home dir). Thin
/// wrapper over the shared base-dir resolution.
pub fn base_dir() -> PathBuf {
    harness_core::config::base_dir("condukt")
}

/// Resolve autonomy through the shared layers for the CURRENT directory.
///
/// A cwd that cannot be read is not "no project": it means the repo the switch
/// belongs to is unknown, so it resolves to OFF with a named warning rather
/// than silently keying the switch on `"."` (CLAUDE.md section 3).
fn resolve_autonomy(config_value: Option<bool>) -> harness_core::autonomy::Resolved {
    match std::env::current_dir() {
        Ok(cwd) => harness_core::autonomy::resolve(&cwd, config_value),
        Err(e) => harness_core::autonomy::Resolved {
            autonomous: false,
            source: harness_core::autonomy::Source::UndeterminedSwitchFile,
            warning: Some(format!(
                "warning: autonomy switch is UNDETERMINED: the current directory \
                 cannot be read ({e}), so the project the switch belongs to is \
                 unknown\nwarning: resolving autonomy to OFF (fail-closed)"
            )),
        },
    }
}

/// Which sources set the RETIRED `single_worktree` setting truthy (backlog
/// 5e5cf0a9). Reads the config file and the env var INDEPENDENTLY of each other
/// and of the merged [`Config`], so a truthy file value is still named when
/// `CONDUKT_SINGLE_WORKTREE=0` overrides it in the final Config (and vice
/// versa). Purely informational: the setting is inert.
pub fn retired_single_worktree_sources() -> Vec<&'static str> {
    let mut out = Vec::new();
    if let Ok(txt) = std::fs::read_to_string(base_dir().join("config.toml")) {
        if let Ok(fc) = toml::from_str::<FileConfig>(&txt) {
            if fc.single_worktree == Some(true) {
                out.push("config.toml `single_worktree = true`");
            }
        }
    }
    if let Ok(v) = std::env::var("CONDUKT_SINGLE_WORKTREE") {
        if parse_autonomous_env(&v) == Some(true) {
            out.push("env CONDUKT_SINGLE_WORKTREE");
        }
    }
    out
}

impl Config {
    /// Defaults <- `~/.condukt/config.toml` <- the shared autonomy switch file
    /// <- environment.
    ///
    /// `Err` when config.toml exists but cannot be read or parsed: the user's
    /// settings (`shared_globs`, `state_dir`, `worktree_base`, `autonomous`,
    /// ...) are then undetermined, and running on the defaults instead would
    /// silently drop them. Only an ABSENT file resolves to the defaults. A
    /// numeric environment override (`CONDUKT_MAX_PARALLEL`,
    /// `CONDUKT_STUCK_TTL_SECS`) that is set but unparseable is `Err` for the
    /// same reason, with the variable and its value in the message; only an
    /// UNSET variable leaves the file / built-in value alone. Every caller must
    /// handle the `Err` deliberately (refuse / block / show it).
    pub fn load() -> Result<Self, String> {
        Self::load_from(std::fs::read_to_string(base_dir().join("config.toml")))
    }

    /// The configuration an ABSENT config.toml resolves to (built-in defaults,
    /// then the autonomy switch file and the environment), without reading the
    /// file — for unit-test fixtures that must not depend on what `$HOME`
    /// holds (a `$HOME` that is not a directory makes [`Config::load`] `Err`).
    #[cfg(test)]
    pub(crate) fn without_config_file() -> Self {
        match Self::load_from(Err(std::io::ErrorKind::NotFound.into())) {
            Ok(cfg) => cfg,
            Err(e) => unreachable!("an absent config.toml resolves to defaults: {e}"),
        }
    }

    /// [`Config::load`] with the raw config.toml read result injected.
    fn load_from(read: std::io::Result<String>) -> Result<Self, String> {
        let base = base_dir();
        let mut cfg = Config {
            worktree_base: base.join("worktrees"),
            default_branch: "main".to_string(),
            shared_globs: Vec::new(),
            max_parallel: 4,
            state_dir: base.join("state"),
            test_command: None,
            stuck_ttl_secs: 1800,
            build_command: None,
            deploy_command: None,
            loop_max_iters: DEFAULT_LOOP_MAX_ITERS,
            autonomous: false,
            autonomy_source: harness_core::autonomy::Source::BuiltinDefault,
            consensus_enabled: false,
            consensus_samples: crate::consensus::DEFAULT_SAMPLES,
            consensus_threshold: crate::consensus::DEFAULT_THRESHOLD,
            adversarial_enabled: false,
            adversarial_size: crate::adversarial::DEFAULT_PANEL,
            adversarial_min_voters: crate::adversarial::DEFAULT_MIN_VOTERS,
            adversarial_block_ratio: crate::adversarial::DEFAULT_BLOCK_RATIO,
            single_worktree: false,
            worker_sandbox_enabled: false,
            worker_sandbox_image: None,
            worker_sandbox_memory: None,
            worker_sandbox_cpus: None,
            worker_sandbox_pids_limit: None,
        };

        // Captured so the shared switch layer below knows whether config.toml
        // said anything at all: `Some(false)` (an explicit "off") and `None`
        // (never mentioned) resolve to the same bool but to different sources.
        let mut file_autonomous: Option<bool> = None;
        if let Some(fc) = parse_file_config(read)? {
            if let Some(v) = fc.worktree_base {
                cfg.worktree_base = expand_tilde(&v);
            }
            if let Some(v) = fc.default_branch {
                cfg.default_branch = v;
            }
            if let Some(v) = fc.shared_globs {
                cfg.shared_globs = v;
            }
            if let Some(v) = fc.max_parallel {
                cfg.max_parallel = v;
            }
            if let Some(v) = fc.state_dir {
                cfg.state_dir = expand_tilde(&v);
            }
            if let Some(t) = fc.test {
                cfg.test_command = t.command;
            }
            if let Some(v) = fc.stuck_ttl_secs {
                cfg.stuck_ttl_secs = v;
            }
            if let Some(v) = fc.autonomous {
                cfg.autonomous = v;
                file_autonomous = Some(v);
            }
            if let Some(lc) = fc.loop_cfg {
                if let Some(v) = lc.build_command {
                    cfg.build_command = Some(v);
                }
                if let Some(v) = lc.deploy_command {
                    cfg.deploy_command = Some(v);
                }
                if let Some(v) = lc.max_iters {
                    cfg.loop_max_iters = v;
                }
            }
            if let Some(cc) = fc.consensus {
                if let Some(v) = cc.enabled {
                    cfg.consensus_enabled = v;
                }
                if let Some(v) = cc.samples {
                    cfg.consensus_samples = v;
                }
                if let Some(v) = cc.threshold {
                    cfg.consensus_threshold = v;
                }
            }
            if let Some(ac) = fc.adversarial {
                if let Some(v) = ac.enabled {
                    cfg.adversarial_enabled = v;
                }
                if let Some(v) = ac.size {
                    cfg.adversarial_size = v;
                }
                if let Some(v) = ac.min_voters {
                    cfg.adversarial_min_voters = v;
                }
                if let Some(v) = ac.block_ratio {
                    cfg.adversarial_block_ratio = v;
                }
            }
            if let Some(v) = fc.single_worktree {
                cfg.single_worktree = v;
            }
            if let Some(w) = fc.worker {
                if let Some(v) = w.sandbox_enabled {
                    cfg.worker_sandbox_enabled = v;
                }
                if let Some(v) = w.docker_image {
                    cfg.worker_sandbox_image = Some(v);
                }
                if let Some(v) = w.memory_limit {
                    cfg.worker_sandbox_memory = Some(v);
                }
                if let Some(v) = w.cpus {
                    cfg.worker_sandbox_cpus = Some(v);
                }
                if let Some(v) = w.pids_limit {
                    cfg.worker_sandbox_pids_limit = Some(v);
                }
            }
        }

        if let Ok(v) = std::env::var("CONDUKT_WORKTREE_BASE") {
            cfg.worktree_base = expand_tilde(&v);
        }
        if let Ok(v) = std::env::var("CONDUKT_DEFAULT_BRANCH") {
            cfg.default_branch = v;
        }
        // A numeric override that is SET but cannot be parsed (a typo, the empty
        // string, a negative number, a non-UTF-8 value) is `Err`, exactly like an
        // unparseable config.toml: the cap / TTL the user meant is undetermined,
        // and falling back to the file or built-in value would silently drop it
        // (backlog d039872d). Only an UNSET variable leaves the value alone.
        // `0` parses and is kept as before (no new range check here).
        if let Some(n) = numeric_env::<usize>("CONDUKT_MAX_PARALLEL")? {
            cfg.max_parallel = n;
        }
        if let Some(n) = numeric_env::<u64>("CONDUKT_STUCK_TTL_SECS")? {
            cfg.stuck_ttl_secs = n;
        }
        // -- the shared autonomy switch: config.toml, then switch file, then env --
        // `harness_core::autonomy::read` owns all three layers, including the
        // `CONDUKT_AUTONOMOUS` override that used to be applied right here, so
        // condukt/ctxrot/autoflow cannot disagree about the order. The env still
        // outranks the durable switch (a switch left on can always be forced off
        // for one invocation); see `crates/condukt/tests/autonomy_invariant.rs`.
        let resolved = resolve_autonomy(file_autonomous);
        cfg.autonomous = resolved.autonomous;
        cfg.autonomy_source = resolved.source;
        if let Some(warning) = resolved.warning {
            // Named, never silent: a switch file that exists but cannot be read
            // must not behave like one that was never set (CLAUDE.md section 1).
            eprintln!("{warning}");
        }
        // Reuses the generic truthy/falsy parser (despite its name) to force the
        // self-consistency switch from the environment, overriding config.toml.
        if let Ok(v) = std::env::var("CONDUKT_CONSENSUS") {
            if let Some(b) = parse_autonomous_env(&v) {
                cfg.consensus_enabled = b;
            }
        }
        // Reuses the generic truthy/falsy parser to force the adversarial panel
        // switch from the environment, overriding config.toml.
        if let Ok(v) = std::env::var("CONDUKT_ADVERSARIAL") {
            if let Some(b) = parse_autonomous_env(&v) {
                cfg.adversarial_enabled = b;
            }
        }
        // RETIRED, inert (backlog 5e5cf0a9): parsed only so
        // `worktree-mode-check` can tell the operator the setting is retired.
        if let Ok(v) = std::env::var("CONDUKT_SINGLE_WORKTREE") {
            if let Some(b) = parse_autonomous_env(&v) {
                cfg.single_worktree = b;
            }
        }
        // Reuses the generic truthy/falsy parser to force worker sandboxing from
        // the environment, overriding config.toml.
        if let Ok(v) = std::env::var("CONDUKT_WORKER_SANDBOX") {
            if let Some(b) = parse_autonomous_env(&v) {
                cfg.worker_sandbox_enabled = b;
            }
        }
        if let Ok(v) = std::env::var("CONDUKT_WORKER_SANDBOX_IMAGE") {
            if !v.trim().is_empty() {
                cfg.worker_sandbox_image = Some(v);
            }
        }
        Ok(cfg)
    }

    /// Global kill switch for the hooks (`CONDUKT_DISABLE=1`).
    pub fn disabled() -> bool {
        std::env::var("CONDUKT_DISABLE")
            .map(|v| v == "1")
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_cycle_roundtrip() {
        for (s, expected) in [
            ("server", ModuleCycle::Server),
            ("client", ModuleCycle::Client),
            ("e2e", ModuleCycle::E2e),
        ] {
            let got = ModuleCycle::from_str(s).expect("should parse");
            assert_eq!(got, expected);
            assert_eq!(got.as_str(), s);
        }
    }

    #[test]
    fn module_cycle_unknown_returns_none() {
        assert!(ModuleCycle::from_str("unknown").is_none());
        assert!(ModuleCycle::from_str("").is_none());
    }

    #[test]
    fn loop_config_parses_from_toml() {
        let toml = r#"
[loop]
build_command = "npm run build"
deploy_command = "kubectl rollout restart deployment/api"
max_iters = 5
"#;
        let fc: FileConfig = toml::from_str(toml).expect("should parse");
        let lc = fc.loop_cfg.expect("loop section present");
        assert_eq!(lc.build_command.as_deref(), Some("npm run build"));
        assert_eq!(
            lc.deploy_command.as_deref(),
            Some("kubectl rollout restart deployment/api")
        );
        assert_eq!(lc.max_iters, Some(5));
    }

    #[test]
    fn loop_max_iters_strict_reads_value_and_defaults_only_when_unset() {
        assert_eq!(
            resolve_loop_max_iters(Ok("[loop]\nmax_iters = 3\n".into())),
            Ok(3)
        );
        assert_eq!(
            resolve_loop_max_iters(Ok("[test]\ncommand = \"x\"\n".into())),
            Ok(DEFAULT_LOOP_MAX_ITERS)
        );
        let absent = std::io::Error::new(std::io::ErrorKind::NotFound, "absent");
        assert_eq!(
            resolve_loop_max_iters(Err(absent)),
            Ok(DEFAULT_LOOP_MAX_ITERS)
        );
    }

    #[test]
    fn loop_max_iters_strict_is_undetermined_when_config_unreadable_or_broken() {
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        assert!(resolve_loop_max_iters(Err(denied)).is_err());
        assert!(resolve_loop_max_iters(Ok("[loop\nmax_iters = 3".into())).is_err());
        assert!(resolve_loop_max_iters(Ok("[loop]\nmax_iters = \"lots\"\n".into())).is_err());
    }

    #[test]
    fn loop_config_defaults_when_absent() {
        let toml = "";
        let fc: FileConfig = toml::from_str(toml).expect("should parse");
        assert!(fc.loop_cfg.is_none());
    }

    #[test]
    fn autonomous_parses_from_toml() {
        let fc: FileConfig = toml::from_str("autonomous = true").expect("should parse");
        assert_eq!(fc.autonomous, Some(true));
    }

    #[test]
    fn autonomous_defaults_none_when_absent() {
        let fc: FileConfig = toml::from_str("").expect("should parse");
        assert_eq!(fc.autonomous, None);
    }

    #[test]
    fn adversarial_config_parses_from_toml() {
        let toml = r#"
[adversarial]
enabled = true
size = 4
min_voters = 3
block_ratio = 0.34
"#;
        let fc: FileConfig = toml::from_str(toml).expect("should parse");
        let ac = fc.adversarial.expect("adversarial section present");
        assert_eq!(ac.enabled, Some(true));
        assert_eq!(ac.size, Some(4));
        assert_eq!(ac.min_voters, Some(3));
        assert_eq!(ac.block_ratio, Some(0.34));
    }

    #[test]
    fn adversarial_config_defaults_none_when_absent() {
        let fc: FileConfig = toml::from_str("").expect("should parse");
        assert!(fc.adversarial.is_none());
    }

    #[test]
    fn single_worktree_parses_from_toml() {
        let fc: FileConfig = toml::from_str("single_worktree = true").expect("should parse");
        assert_eq!(fc.single_worktree, Some(true));
    }

    #[test]
    fn single_worktree_defaults_none_when_absent() {
        let fc: FileConfig = toml::from_str("").expect("should parse");
        assert_eq!(fc.single_worktree, None);
    }

    #[test]
    fn worker_config_parses_from_toml() {
        let toml = r#"
[worker]
sandbox_enabled = true
docker_image = "alpine:3.20"
memory_limit = "512m"
cpus = "1.5"
pids_limit = 256
"#;
        let fc: FileConfig = toml::from_str(toml).expect("should parse");
        let w = fc.worker.expect("worker section present");
        assert_eq!(w.sandbox_enabled, Some(true));
        assert_eq!(w.docker_image.as_deref(), Some("alpine:3.20"));
        assert_eq!(w.memory_limit.as_deref(), Some("512m"));
        assert_eq!(w.cpus.as_deref(), Some("1.5"));
        assert_eq!(w.pids_limit, Some(256));
    }

    #[test]
    fn worker_config_defaults_none_when_absent() {
        let fc: FileConfig = toml::from_str("").expect("should parse");
        assert!(fc.worker.is_none());
    }

    #[test]
    fn worker_sandbox_env_uses_truthy_parser() {
        // CONDUKT_WORKER_SANDBOX is resolved through the shared truthy/falsy
        // parser (same mechanism as CONDUKT_AUTONOMOUS / CONDUKT_SINGLE_WORKTREE).
        assert_eq!(parse_autonomous_env("1"), Some(true));
        assert_eq!(parse_autonomous_env("on"), Some(true));
        assert_eq!(parse_autonomous_env("off"), Some(false));
        assert_eq!(parse_autonomous_env("maybe"), None);
    }

    #[test]
    fn autonomous_env_truthy_and_falsy() {
        for v in ["1", "true", "TRUE", "yes", "on", " True "] {
            assert_eq!(parse_autonomous_env(v), Some(true), "{v:?} should be true");
        }
        for v in ["0", "false", "No", "off"] {
            assert_eq!(
                parse_autonomous_env(v),
                Some(false),
                "{v:?} should be false"
            );
        }
        for v in ["", "maybe", "2", "enabled"] {
            assert_eq!(parse_autonomous_env(v), None, "{v:?} should be None");
        }
    }
}
