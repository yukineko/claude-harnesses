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
    /// The value of a whole word that is exactly `$(mktemp -d ...)` (see [`super::fresh_mktemp`]):
    /// a directory that did not exist before, or nothing. Any longer word that holds it is
    /// reported as [`CMD_SUBST`] instead (`finish` in `words.rs`).
    pub const FRESH_TEMP: &str = "a fresh directory made by mktemp -d";
}

/// Is the program of a `$( )` exactly `mktemp -d` with only the flags `-d`, `-t`, `-q` (any
/// order, at least `-d`) and at most one template word of plain name characters (no `/`, no
/// expansion)? Its output is a path that did not exist before (or nothing when it fails).
pub(super) fn fresh_mktemp(prog: &str) -> bool {
    let mut words = prog.split_whitespace();
    if words.next() != Some("mktemp") {
        return false;
    }
    let (mut dir, mut template) = (false, 0);
    for w in words {
        match w {
            "-d" | "-dt" | "-td" | "-dq" | "-qd" => dir = true,
            "-t" | "-q" | "-tq" | "-qt" => {}
            _ if w
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
                && !w.starts_with('-') =>
            {
                template += 1;
            }
            _ => return false,
        }
    }
    dir && template <= 1
}

/// `(HOME, TMPDIR, CDPATH)` as the hook states them.
type HookVars = (Option<String>, Option<String>, Option<String>);

thread_local! {
    /// Set by every opacity that is not definition-only (`mark_other_opacity`)
    /// during a pass, wherever it comes from (eval, trap, a source, an
    /// unmodelled command, an indirect call, ...); read by `run_passes`.
    static SAW_OTHER_OPACITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`defer_refusal`] / [`note_emitted`] / [`take_refusal`].
    static DEFERRED_REFUSAL: RefCell<Option<Cause>> = const { RefCell::new(None) };
    static LOOP_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static EMITTED_UNDETERMINED_WORD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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

// Names shadowing builtins (leader rulings 2026-11-29; round 4: the taint is
// structural, not a list of sources). A function defined anywhere on the line
// (`function_names` is NOT scoped: a subshell, an unexecuted branch and an
// uncalled body all count) is a shadow of its name. Beyond that, once the
// state is opaque for ANY cause other than a function definition (`eval`,
// `enable`, `trap`, `source`, a call of a user function, an unmodelled
// command, ... : `OTHER_OPACITY`), every modelled builtin name may be a
// shadow. The two exceptions are the ones that never set the marker: a line
// that only DEFINES a function and does not call it, and the r21
// `. "$HOME/.cargo/env"` (which keeps the state). A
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

/// What a pass assumes about shadowing, found by the previous pass
/// (`function::run_passes`): a body runs at call time in the caller's state
/// but is evaluated at its definition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ShadowWorld {
    /// Every function name defined anywhere on the line (any order, any scope).
    pub names: Vec<String>,
    /// Something on the line made the state opaque for a reason other than a
    /// definition (or the call-by-name of a function, whose state is checked
    /// at the call): every body may then see shadowed builtins, so every body
    /// is evaluated as opaque for a real reason too (no trusted `local`). No
    /// call site is detected: a call through `eval`, `trap` or an indirect
    /// name is covered because the cause itself is seen.
    pub tainted_bodies: bool,
    /// Output of a pass: it saw such a cause, or a call by name in an
    /// already-opaque state. Never part of the comparison.
    pub marked_call: bool,
}

/// Start of a pass: forget what the previous one saw.
pub(super) fn reset_saw_other_opacity() {
    SAW_OTHER_OPACITY.with(|c| c.set(false));
    DEFERRED_REFUSAL.with(|d| *d.borrow_mut() = None);
    EMITTED_UNDETERMINED_WORD.with(|f| f.set(false));
    LOOP_DEPTH.with(|d| d.set(0));
}

/// End of a pass: whether it saw a non-definition opacity.
pub(super) fn saw_other_opacity() -> bool {
    SAW_OTHER_OPACITY.with(|c| c.get())
}

impl Env {
    /// The state a function body is evaluated in.
    pub(super) fn body_state(tainted: bool) -> Env {
        let mut body = Env::initial();
        let why = "function body: runs when the function is called";
        if tainted {
            body.make_opaque(why);
        } else {
            body.make_opaque_for_definition(why);
        }
        body
    }

    /// Called by every `make_opaque`.
    pub(super) fn mark_other_opacity(&mut self) {
        SAW_OTHER_OPACITY.with(|c| c.set(true));
        self.vars.insert(
            OTHER_OPACITY.to_string(),
            Value::Undetermined("opaque".into()),
        );
    }

    /// Any name may have the integer attribute: the state is opaque for a reason beyond a sourced
    /// file (`other_opaque`).
    pub(super) fn may_be_integer(&self) -> bool {
        self.opaque && self.other_opaque
    }

    /// `make_opaque` for a `.` / `source`: the sourced file may have changed anything bound before
    /// it, but not what the line assigns AFTER it ([`Env::bind_after_source`]).
    pub(super) fn make_opaque_source(&mut self, why: &str) {
        let other = self.other_opaque;
        self.make_opaque(why);
        self.other_opaque = other;
    }

    /// Binds `name` to `v`. An assignment made after a source, in a state opaque only through
    /// sourced files, is what the line says; in any other opaque (or readonly) state it is not
    /// trusted.
    pub(super) fn bind(&mut self, name: &str, v: Value) {
        let after_source = self.opaque && !self.other_opaque && !self.readonly.contains(name);
        if after_source {
            self.pinned.insert(name.to_string());
        }
        let v = if (self.opaque && !after_source) || self.readonly.contains(name) {
            super::undet(format!(
                "{name}: assignment not trusted (readonly / opaque)"
            ))
        } else {
            v
        };
        self.vars.insert(name.to_string(), v);
    }

    /// `make_opaque` for a function definition: it does not count as another
    /// cause of opacity, so a shadowed builtin's own checks are not widened
    /// by it alone (a CALL of the function is another cause, see
    /// `shadowed_effects`).
    pub(super) fn make_opaque_for_definition(&mut self, why: &str) {
        let had = self.vars.contains_key(OTHER_OPACITY);
        let saw = saw_other_opacity();
        self.make_opaque(why);
        SAW_OTHER_OPACITY.with(|c| c.set(saw));
        if !had {
            self.vars.remove(OTHER_OPACITY);
        }
    }
}

impl Ev {
    /// Whether `name` may be a function / alias rather than the builtin.
    pub(super) fn is_shadowed(&self, env: &Env, name: &str) -> bool {
        self.function_names.iter().any(|f| f == name)
            || (MODELLED.contains(&name) && env.vars.contains_key(OTHER_OPACITY))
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
        let marked = env.vars.contains_key(OTHER_OPACITY);
        // A call of a user function in an already-opaque state: its body (run
        // at call time in this state) may see shadowed builtins.
        self.shadow.marked_call |= marked && self.function_names.iter().any(|f| f == name);
        // Top level, opaque only because a function was DEFINED: nothing ran
        // that could have given a name the integer attribute, so "any name may
        // be integer" is not assumed for the builtin's checks (explicit
        // attributes and subscripts are still checked). Inside a body the
        // caller's attributes are unknown: no relief.
        if !marked && self.function_depth == 0 {
            env.opaque = false;
        }
        let args = sc.argv.get(1..).unwrap_or(&[]);
        let mut out = self.builtin_effects(sc, name, args, decl_names, env)?;
        let why = format!("`{name}` may be a function or alias");
        // The call by name is not itself a taint of the bodies: the state it
        // is made in is (`marked_call` above), and a later call sees this one.
        let saw = saw_other_opacity();
        out.ok.make_opaque(&why);
        out.fail.make_opaque(&why);
        SAW_OTHER_OPACITY.with(|c| c.set(saw));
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

/// An arithmetic refusal (the integer-attribute check of an assignment,
/// `Env::int_assign`) is DEFERRED, not propagated: the walk goes on, so a
/// command word the text does not determine (`$UNSET`) that comes before or
/// after it is still emitted and judged (review b2be M1, a586 N1). Bailing out
/// threw the emitted body away: the whole analysis became `Undetermined`, which
/// reads as no opinion (Allow) for a command outside Table B, while the same
/// body in a shape that never hit the check was denied. [`take_refusal`] turns
/// the deferred cause back into the refusal at the end of the pass, unless an
/// emitted undetermined command word makes the script non-Allow by itself.
///
/// Only inside a loop ([`in_loop`]): there the fixpoint re-runs the body in the
/// state the body itself made opaque, so the refusal fires on a pass whose
/// emitted commands the bail-out discards. Straight-line code keeps its refusal
/// (pinned by `env_arith_opaque::undetermined_command_word_then_env_assign_is_unsupported`).
pub(super) fn defer_refusal(checked: Result<(), Cause>) -> Result<(), Cause> {
    if LOOP_DEPTH.with(|d| d.get()) == 0 {
        return checked;
    }
    if let Err(c) = checked {
        DEFERRED_REFUSAL.with(|d| {
            d.borrow_mut().get_or_insert(c);
        });
    }
    Ok(())
}

/// `arith::check_value` whose refusal is deferred inside a loop ([`defer_refusal`]).
pub(super) fn check_value_deferred(
    v: &Value,
    lookup: super::super::arith::Lookup,
) -> Result<(), Cause> {
    defer_refusal(super::super::arith::check_value(v, lookup))
}

/// Alive while a loop (`for` / `while` / `until`) is evaluated: its refusals are deferred.
pub(super) struct LoopGuard;

impl LoopGuard {
    pub(super) fn enter() -> Self {
        LOOP_DEPTH.with(|d| d.set(d.get() + 1));
        LoopGuard
    }
}

impl Drop for LoopGuard {
    fn drop(&mut self) {
        LOOP_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// The command `c` is being emitted: remember an undetermined command word.
pub(super) fn note_emitted(c: &SimpleCommand) {
    // The command word is the first word behind a leading `builtin` / `command` chain
    // (`command $X`, `command -- $X`, `builtin $X`: review e311 Q1), like bare `$X`.
    let head = c.argv.iter().find(|w| {
        !matches!(&w.value, Value::Literal(s) if matches!(s.as_str(), "builtin" | "command" | "--" | "-p"))
    });
    if matches!(head.map(|w| &w.value), Some(Value::Undetermined(_))) {
        EMITTED_UNDETERMINED_WORD.with(|f| f.set(true));
    }
}

/// End of a pass: the deferred refusal, if the script carries no emitted
/// undetermined command word (that word is judged non-Allow on its own).
pub(super) fn take_refusal() -> Result<(), Cause> {
    let word = EMITTED_UNDETERMINED_WORD.with(|f| f.replace(false));
    match DEFERRED_REFUSAL.with(|d| d.borrow_mut().take()) {
        Some(c) if !word => Err(c),
        _ => Ok(()),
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
