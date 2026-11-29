//! What the shared word-expansion facade (`expand.rs`, D-0) needs from the
//! evaluator, kept out of `eval.rs` (repository file-size cap): the reason
//! phrases it classifies on, the hook's `HOME` / `TMPDIR` it installs, and
//! the three places where the evaluator answers more precisely ONLY while the
//! facade is evaluating ("facade mode"), so no legacy caller's verdict moves.

use super::super::{Value, Word};
use std::cell::RefCell;

/// Phrases the evaluator puts in the reason of an `Undetermined` value. The
/// facade reads them to say WHY a word has no value, so the evaluator formats
/// them from these constants (one source for the text, no copy that can
/// drift).
pub(in crate::detect::ast) mod reason {
    pub const CMD_SUBST: &str = "output only known at run time";
    pub const ARITH: &str = "arithmetic is evaluated at run time";
    pub const PARAM_OP: &str = "parameter operation not evaluated";
    pub const PROC_SUBST: &str = "process substitution: a /dev/fd path";
    pub const WORD_SPLIT: &str = "is word-split";
    pub const PATHNAME: &str = "is pathname-expanded";
    pub const GLOB: &str = "is a glob pattern";
    pub const BRACE: &str = "is brace-expanded";
    pub const OPAQUE: &str = "an earlier command may have changed any variable";
}

/// `(HOME, TMPDIR, CDPATH)` as the hook states them.
type HookVars = (Option<String>, Option<String>, Option<String>);

thread_local! {
    /// The hook's `HOME` / `TMPDIR` as the facade ([`with_hook_vars`]) states
    /// them. `None` (the default, every existing caller) reads `HOME` from the
    /// process environment as before and binds no `TMPDIR`.
    static HOOK_VARS: RefCell<Option<HookVars>> = const { RefCell::new(None) };
}

/// Run `f` with the hook's `HOME` and `TMPDIR` given explicitly (`None` = not
/// known: `Undetermined`, never a fallback to the process environment). The
/// previous state is restored when `f` returns or unwinds.
///
/// Inside `f` the evaluator is in FACADE MODE ([`facade_mode`]): the facade
/// asks it questions the legacy callers' verdicts must not see answered
/// differently (D-0 changes no verdict), so each is answered more precisely
/// only here: `pushd DIR` ([`pushd_is_cd`]), CDPATH from the hook alone
/// ([`cdpath_set`]) and `\xHH` in `$'..'` (`support::decode_ansi_c`).
pub(in crate::detect::ast) fn with_hook_vars<R>(
    home: Option<&str>,
    tmpdir: Option<&str>,
    cdpath: Option<&str>,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<HookVars>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            HOOK_VARS.with(|h| *h.borrow_mut() = prev);
        }
    }
    let vars = (
        home.map(str::to_string),
        tmpdir.map(str::to_string),
        cdpath.map(str::to_string),
    );
    let _restore = Restore(HOOK_VARS.with(|h| h.replace(Some(vars))));
    f()
}

/// True while [`with_hook_vars`] is on the stack (the facade's evaluation).
pub(in crate::detect::ast) fn facade_mode() -> bool {
    HOOK_VARS.with(|h| h.borrow().is_some())
}

/// `HOME` of the hook's own process environment (or, in facade mode, the one
/// the facade was given), when it is a non-empty absolute path made only of
/// `[A-Za-z0-9/._+,:@%^-]` (ruling 12) — the same rule the static resolver
/// applies before it substitutes `HOME` (`readings/static_bindings.rs`
/// `hook_home`), so both layers agree on when `HOME` is Known. Anything else
/// (unset, relative, not UTF-8, a blank or other special character) leaves
/// `$HOME` / `~` `Undetermined`.
pub(super) fn hook_home() -> Option<String> {
    let given = HOOK_VARS.with(|h| h.borrow().as_ref().map(|v| v.0.clone()));
    let home = match given {
        Some(h) => h,
        None => std::env::var("HOME").ok(),
    };
    home.filter(|h| safe_abs_dir(h))
}

/// The hook's `TMPDIR` given through [`with_hook_vars`], under the same
/// absolute-and-safe-characters rule as `HOME`. Outside facade mode nothing is
/// bound (the process environment is not read), which is what every existing
/// caller got before.
pub(super) fn hook_tmpdir() -> Option<String> {
    HOOK_VARS
        .with(|h| h.borrow().as_ref().and_then(|v| v.1.clone()))
        .filter(|t| safe_abs_dir(t))
}

fn safe_abs_dir(h: &str) -> bool {
    h.starts_with('/')
        && h.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '/' | '.' | '_' | '+' | ',' | ':' | '@' | '%' | '^' | '-')
        })
}

/// True when `v` is the literal `<hook HOME>/.cargo/env` (r21 exemption).
/// Also read by [`super::super::is_rustup_env_source`].
pub(in crate::detect::ast) fn is_cargo_env(v: &Value) -> bool {
    matches!((v, hook_home()), (Value::Literal(p), Some(h))
        if *p == format!("{}/.cargo/env", h.trim_end_matches('/')))
}

/// Facade mode only: `pushd DIR` (one literal operand that is not an option
/// or a `+N` / `-N` stack rotation) changes the directory exactly as `cd DIR`
/// does, and does nothing when it fails.
pub(super) fn pushd_is_cd(args: &[Word]) -> bool {
    facade_mode()
        && matches!(args, [a] if matches!(&a.value,
            Value::Literal(s) if !s.starts_with(['+', '-'])))
}

// Function names shadowing builtins (leader ruling 2026-11-29): a function
// defined earlier on the line whose name is a modelled builtin (`cd`, `pushd`,
// `export`, `declare`, `eval`, ...) makes a later use of that name a function
// call, not the builtin. `Eval::simple` then does not read it as a declaration
// and `Eval::effects` models none of the builtin's effects: the state becomes
// opaque (cwd Undetermined, no Known binding made by the call). This applies to
// every caller of `analyze_with_function_definitions`, not only the facade;
// the change can only move a verdict toward Ask / Deny.

/// Whether CDPATH makes a relative `cd` unresolvable. In facade mode ONLY the
/// hook's own value ([`with_hook_vars`], `HookEnv.cdpath`) counts: the process
/// environment is never read (leader ruling 2026-11-29). Outside facade mode
/// it is the process environment, as every legacy caller always had it.
pub(super) fn cdpath_set() -> bool {
    match HOOK_VARS.with(|h| h.borrow().as_ref().map(|v| v.2.clone())) {
        Some(given) => given.is_some_and(|v| !v.is_empty()),
        None => std::env::var_os("CDPATH").is_some_and(|v| !v.is_empty()),
    }
}

/// The reason of a `for` variable whose list has no value: it keeps the cause
/// of the first list word that has none (the facade reads it).
pub(super) fn loop_var_why(list_why: &Option<String>) -> String {
    const BASE: &str = "loop variable over a list not determined from the text";
    match list_why {
        Some(r) => format!("{BASE}: {r}"),
        None => BASE.to_string(),
    }
}
