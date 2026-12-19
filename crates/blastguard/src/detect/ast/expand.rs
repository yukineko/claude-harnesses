//! The shared word-expansion facade (D-0 of the blastguard redesign; user
//! ruling 2026-11-29: quoting, double quotes, variable expansion, cwd and
//! globs are handled ONCE).
//!
//! A thin, public view of what the evaluator (`eval.rs`, `eval/words.rs`,
//! `eval/cwd.rs`) already proves from the command text. It parses with the
//! same brush parse, evaluates with the same evaluator and only RENAMES the
//! result: every word is [`WordVal::Known`] (fully determined text),
//! [`WordVal::Complex`] (the text alone cannot give a value, and [`Complexity`]
//! says why) or [`WordVal::Undetermined`] (a name or directory the line does
//! not bind). There is no unquote / escape / tilde code here; the evaluator
//! is the only place that decides a value.
//!
//! D-0 changes no verdict: nothing in `judge.rs` or the existing callers
//! reads this module.
//!
//! # Fail-closed
//!
//! Anything this facade cannot classify is `Undetermined`, never `Known`: a
//! reason text it does not recognise is [`WordVal::Undetermined`]; a parse
//! failure, a line over the parse caps or a panic is `Err`, never an empty
//! command list (an empty list reads as "nothing to check").
//!
//! # Hook environment
//!
//! `$HOME`, `~`, `$TMPDIR` and the cwd come from [`HookEnv`], not from the
//! process environment (`None`, or a `HOME` / `TMPDIR` that is not an
//! absolute path of safe characters, is `Undetermined`). The state is
//! installed per call (thread-local, restored on return or unwind).

use super::eval::{reason, with_hook_dir, with_hook_vars, HOOK_CWD};
use super::{Analysis, FdTarget, RedirTarget, SimpleCommand, Value};

/// Why a word has no single text value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Complexity {
    /// A pathname pattern (`*`, `?`, `[..]`), also an unquoted bound value
    /// that contains one (`F='*'; rm $F`).
    Glob,
    Brace,
    /// `$(..)` or backticks.
    CommandSubst,
    Arith,
    /// A parameter operator (`${x:-y}`, `${x%/*}`, `${#x}`), bound or not.
    ParamOp,
    /// `<(..)` / `>(..)`.
    ProcSubst,
    /// The value comes from code the line does not spell out, or from a
    /// command that may have changed any variable: `eval x` (every later
    /// value is `Undetermined`), `source`, a function call, a name that a
    /// function definition shadows, and the OPTION forms of the declaration
    /// builtins (`declare -n F=/x`, `readonly -n ...`, `export -n`). A plain
    /// `declare F=/x` / `readonly F=/x` is NOT derived: it binds `F` and
    /// `$F` is `Known("/x")`.
    ///
    /// Stated exception (user ruling r21, 2026-11-18): `. "$HOME/.cargo/env"`
    /// (the hook's own `HOME`, no prefix assignment) is rustup's PATH setup
    /// only and KEEPS the bindings: `F=/tmp/x; . "$HOME/.cargo/env"; rm $F`
    /// is `Known("/tmp/x")`. Any other `.` / `source` makes later values
    /// derived.
    Derived,
    /// An unquoted bound value that would be split into several words
    /// (`F="a b"; rm $F`).
    WordSplit,
}

/// The reason of a word whose whole value is the fresh directory of a `$(mktemp -d)`.
pub const FRESH_TEMP_REASON: &str = reason::FRESH_TEMP;

/// Where a value is missing: carries the evaluator's reason text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvGap {
    reason: String,
}

impl EnvGap {
    /// The evaluator's reason this word (or cwd) has no value.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordVal {
    /// Fully determined text.
    Known(String),
    /// The text alone cannot give a value.
    Complex(Complexity),
    /// A `$NAME` (or cd target / `~user`) that is neither bound on the line
    /// nor in the hook env.
    Undetermined(EnvGap),
}

/// The hook's own environment, as the hook payload and process state state it.
#[derive(Debug, Clone, Default)]
pub struct HookEnv {
    /// `$HOME` / `~`; `None` or a non-absolute path => `Undetermined`.
    pub home: Option<String>,
    /// `$TMPDIR`; `None` or a non-absolute path => `Undetermined`.
    pub tmpdir: Option<String>,
    /// The hook's cwd; `None` => the cwd is `Undetermined` when no `cd` applies.
    pub cwd: Option<String>,
    /// CDPATH, taken ONLY from here (never from the process environment):
    /// `Some(non-empty)` makes the cwd after a relative `cd` `Undetermined`;
    /// `None` or empty means `cd sub` is `Known(<cwd>/sub)`.
    pub cdpath: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleCmd {
    /// `argv[0]` is the command word. Empty for assignment-only /
    /// redirect-only commands.
    pub argv: Vec<WordVal>,
    /// Known(hook cwd) when no `cd` applies; Known(abs path) after a literal
    /// `cd` / `pushd` that cannot have failed (`&&`); otherwise
    /// `Undetermined` (never guessed).
    pub cwd: WordVal,
    /// Path-like redirect targets in source order, AS WRITTEN (not joined to
    /// `cwd`). Fd duplications (`2>&1`) and heredocs are not listed.
    pub redirect_targets: Vec<WordVal>,
}

/// The line could not be expanded; never an empty command list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandError {
    reason: String,
}

impl ExpandError {
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl std::fmt::Display for ExpandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot expand the command line: {}", self.reason)
    }
}

impl std::error::Error for ExpandError {}

/// Every simple command that may execute, in execution order and flat
/// (subshell, group, loop-body and branch commands all appear; a `for` over
/// N literal words yields its body N times with the variable bound), each
/// with its words classified. A parse failure is `Err`.
pub fn expand_command(src: &str, env: &HookEnv) -> Result<Vec<SimpleCmd>, ExpandError> {
    let analysis = with_hook_dir(env.cwd.as_deref(), || {
        with_hook_vars(
            env.home.as_deref(),
            env.tmpdir.as_deref(),
            env.cdpath.as_deref(),
            || super::analyze_with_function_definitions(src),
        )
    });
    match analysis {
        Analysis::Known(script) => Ok(script
            .commands
            .iter()
            .map(|c| simple_cmd(c, env.cwd.as_deref()))
            .collect()),
        Analysis::Undetermined(cause) => Err(ExpandError {
            reason: format!("{cause:?}"),
        }),
    }
}

fn simple_cmd(c: &SimpleCommand, hook_cwd: Option<&str>) -> SimpleCmd {
    SimpleCmd {
        argv: c.argv.iter().map(|w| word_val(&w.value)).collect(),
        cwd: match &c.cwd {
            // No `cd` applies: the command runs in the hook's cwd, which the
            // evaluator does not carry in the value (it is not in the text).
            Value::Undetermined(r)
                if r == HOOK_CWD && hook_cwd.is_some_and(|d| d.starts_with('/')) =>
            {
                WordVal::Known(hook_cwd.unwrap_or_default().to_string())
            }
            v => word_val(v),
        },
        redirect_targets: c
            .redirects
            .iter()
            .filter_map(|r| match &r.target {
                // As written, before the evaluator placed it against the cwd.
                RedirTarget::Path(placed) => Some(word_val(r.written.as_ref().unwrap_or(placed))),
                // `>&$X` may be a file name: say so rather than drop it.
                RedirTarget::Fd(FdTarget::Undetermined(why)) => {
                    Some(WordVal::Undetermined(EnvGap {
                        reason: why.clone(),
                    }))
                }
                _ => None,
            })
            .collect(),
    }
}

fn word_val(v: &Value) -> WordVal {
    match v {
        Value::Literal(s) => WordVal::Known(s.clone()),
        Value::Undetermined(why) => from_reason(why),
    }
}

/// The evaluator's reason text ends in the constant phrase of its cause
/// ([`reason`]); a reason it does not recognise stays `Undetermined`.
fn from_reason(why: &str) -> WordVal {
    let kind = if why.ends_with(reason::CMD_SUBST) {
        Complexity::CommandSubst
    } else if why.ends_with(reason::ARITH) {
        Complexity::Arith
    } else if why.ends_with(reason::PARAM_OP) {
        Complexity::ParamOp
    } else if why == reason::PROC_SUBST {
        Complexity::ProcSubst
    } else if why.ends_with(reason::WORD_SPLIT) {
        Complexity::WordSplit
    } else if why.ends_with(reason::PATHNAME) || why.ends_with(reason::GLOB) {
        Complexity::Glob
    } else if why.ends_with(reason::BRACE) {
        Complexity::Brace
    } else if why.ends_with(reason::OPAQUE) {
        Complexity::Derived
    } else {
        return WordVal::Undetermined(EnvGap {
            reason: why.to_string(),
        });
    };
    WordVal::Complex(kind)
}

/// One simple command as the 2026-12-08 policy rules read it (project `permissions.deny` rows,
/// target-path variables, globs; docs/specs/blastguard-policy.md section 7): the words, and the
/// WRITE redirect targets only (`>`, `>>`, `>|`, `<>`, `&>`, `&>>`, `>&word`), so a read
/// redirect (`cat < FILE`) is not a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyCmd {
    /// `argv[0]` is the command word (empty for assignment-only / redirect-only commands).
    pub argv: Vec<WordVal>,
    /// The source text of each `argv` word (parallel to `argv`), quotes included. Only for the
    /// part of a word whose value is undetermined (`of=$X`): the parsed value has no text then.
    pub argv_raw: Vec<String>,
    /// Write-redirect targets AS WRITTEN (not joined to the cwd).
    pub write_targets: Vec<WordVal>,
    /// Names bound by prefix assignments (`GIT_DIR=x git status`, or `X=v` alone).
    pub assignment_names: Vec<String>,
    /// The cwd the command runs in when the text determines it (after a literal `cd`);
    /// undetermined otherwise (also when no `cd` applies: the hook's own cwd).
    pub cwd: harness_core::verdict::Determination<String>,
}

impl PolicyCmd {
    /// `cwd` is undetermined only because no `cd` applies (the command runs in the hook's cwd),
    /// not because a `cd` could not be placed.
    pub fn cwd_is_hook_cwd(&self) -> bool {
        matches!(&self.cwd, harness_core::verdict::Determination::Undetermined(why)
            if why.as_str() == HOOK_CWD)
    }
}

/// [`expand_command`] with write-redirect targets kept apart from read redirects. Same parse,
/// same evaluator, same `Err` on an unreadable line (the caller decides what that means).
pub fn policy_commands(src: &str, env: &HookEnv) -> Result<Vec<PolicyCmd>, ExpandError> {
    use super::RedirOp;
    let analysis = with_hook_dir(env.cwd.as_deref(), || {
        with_hook_vars(
            env.home.as_deref(),
            env.tmpdir.as_deref(),
            env.cdpath.as_deref(),
            || super::analyze_with_function_definitions(src),
        )
    });
    match analysis {
        Analysis::Known(script) => Ok(script
            .commands
            .iter()
            .map(|c| PolicyCmd {
                argv: c.argv.iter().map(|w| word_val(&w.value)).collect(),
                argv_raw: c.argv.iter().map(|w| w.raw.clone()).collect(),
                assignment_names: c.assignments.iter().map(|(n, _)| n.clone()).collect(),
                cwd: match &c.cwd {
                    super::Value::Literal(p) => {
                        harness_core::verdict::Determination::known(p.clone())
                    }
                    super::Value::Undetermined(why) => {
                        harness_core::verdict::Determination::undetermined(why.clone())
                    }
                },
                write_targets: c
                    .redirects
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.op,
                            RedirOp::Out
                                | RedirOp::Append
                                | RedirOp::Clobber
                                | RedirOp::InOut
                                | RedirOp::OutErr
                                | RedirOp::AppendOutErr
                                | RedirOp::DupOut
                        )
                    })
                    .filter_map(|r| match &r.target {
                        RedirTarget::Path(placed) => {
                            Some(word_val(r.written.as_ref().unwrap_or(placed)))
                        }
                        RedirTarget::Fd(FdTarget::Undetermined(why)) => {
                            Some(WordVal::Undetermined(EnvGap {
                                reason: why.clone(),
                            }))
                        }
                        _ => None,
                    })
                    .collect(),
            })
            .collect()),
        Analysis::Undetermined(cause) => Err(ExpandError {
            reason: format!("{cause:?}"),
        }),
    }
}
