//! What the shared word-expansion facade (`expand.rs`, D-0) needs from the
//! evaluator, kept out of `eval.rs` (repository file-size cap): the reason
//! phrases it classifies on, the hook's `HOME` / `TMPDIR` it installs, and
//! the three places where the evaluator answers more precisely ONLY while the
//! facade is evaluating ("facade mode"), so no legacy caller's verdict moves.

use super::super::{Cause, SimpleCommand, Value, Word};
use super::{DeclArg, Env, Ev, Outcome};
use std::cell::RefCell;
use std::collections::BTreeMap;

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

/// Builtins whose effects the evaluator models: a shadow of one of these
/// matters.
const MODELLED: &[&str] = &[
    "cd", "pushd", "popd", "export", "declare", "typeset", "readonly", "local", "unset", "source",
    ".", "eval", "printf", "read", "let",
];

/// Marker key in `Env::vars` (not an identifier, never read as a variable; the
/// same trick as the `typeset -T` tie): this line ran something that may
/// define a function or alias named like a builtin.
const SHADOW_POSSIBLE: &str = "\u{1}shadow-possible";

// Names shadowing builtins (leader rulings 2026-11-29). A function defined
// anywhere on the line (`function_names` is NOT scoped: a subshell, an
// unexecuted branch and an uncalled body all count) or, once the line ran
// `eval`, `source` / `.` (except the r21 `. "$HOME/.cargo/env"`), `alias` or
// `shopt -s expand_aliases`, any modelled builtin name, may be a shadow. A
// shadowed use is NOT skipped: `Ev::shadowed_effects` runs every effect and
// check the builtin itself would run (so an Err the builtin raises stays an
// Err), then makes the state opaque (cwd Undetermined, no Known binding), so
// that part can only move a verdict toward Ask / Deny. One check is NOT kept:
// when the state is opaque ONLY because a function was defined (no
// `OTHER_OPACITY` marker), the "any name may be integer" assumption of the
// opaque state is not applied to the call, because a definition alone gives no
// name the integer attribute (a call of the function, `eval`, ... would set the
// marker). In that case an assignment such as `export(){ :; }; export F=/x`
// is not an Err, which the same line without the definition would not be
// either. Explicit attributes and subscripts are still checked. This applies
// to every caller of `analyze_with_function_definitions`, not only the facade.
/// Marker key in `Env::vars`: the state is opaque for a reason other than a
/// function DEFINITION (which changes nothing until a call). Joins keep it
/// when either path has it.
const OTHER_OPACITY: &str = "\u{1}opaque-not-by-definition";

impl Env {
    /// Called by every `make_opaque`.
    pub(super) fn mark_other_opacity(&mut self) {
        self.vars.insert(
            OTHER_OPACITY.to_string(),
            Value::Undetermined("opaque".into()),
        );
    }

    /// `make_opaque` for a function definition: it does not count as another
    /// cause of opacity, so a shadowed builtin's own checks are not widened
    /// by it alone (a CALL of the function is another cause, see
    /// `shadowed_effects`).
    pub(super) fn make_opaque_for_definition(&mut self, why: &str) {
        let had = self.vars.contains_key(OTHER_OPACITY);
        self.make_opaque(why);
        if !had {
            self.vars.remove(OTHER_OPACITY);
        }
    }

    /// Record, before `name` runs, that it may define a function or alias.
    pub(super) fn note_shadow_source(&mut self, name: &str, sc: &SimpleCommand) {
        let args = sc.argv.get(1..).unwrap_or(&[]);
        let r21 = !self.rustup_lost
            && sc.assignments.is_empty()
            && matches!(args, [w] if is_cargo_env(&w.value));
        let taints = match name {
            "eval" | "alias" | "builtin" | "command" => true,
            "." | "source" => !r21,
            "shopt" => args.iter().any(|a| match &a.value {
                Value::Literal(s) => s.contains("expand_aliases"),
                Value::Undetermined(_) => true,
            }),
            _ => false,
        };
        if taints {
            self.vars.insert(
                SHADOW_POSSIBLE.to_string(),
                Value::Undetermined("shadowing possible".into()),
            );
        }
    }
}

impl Ev {
    /// Whether `name` may be a function / alias rather than the builtin.
    pub(super) fn is_shadowed(&self, env: &Env, name: &str) -> bool {
        self.function_names.iter().any(|f| f == name)
            || (MODELLED.contains(&name) && env.vars.contains_key(SHADOW_POSSIBLE))
    }

    /// A possibly shadowed `name`: every check the builtin would run, then an
    /// opaque state on both outcomes.
    pub(super) fn shadowed_effects(
        &mut self,
        sc: &SimpleCommand,
        name: &str,
        decl_names: &BTreeMap<usize, DeclArg>,
        mut env: Env,
    ) -> Result<Outcome, Cause> {
        // Opaque only because a function was DEFINED: nothing ran that could
        // have given a name the integer attribute, so "any name may be
        // integer" is not assumed for the builtin's checks (explicit
        // attributes and subscripts are still checked).
        if !env.vars.contains_key(OTHER_OPACITY) {
            env.opaque = false;
        }
        let args = sc.argv.get(1..).unwrap_or(&[]);
        let mut out = self.builtin_effects(sc, name, args, decl_names, env)?;
        let why = format!("`{name}` may be a function or alias");
        out.ok.make_opaque(&why);
        out.fail.make_opaque(&why);
        Ok(out)
    }
}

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
