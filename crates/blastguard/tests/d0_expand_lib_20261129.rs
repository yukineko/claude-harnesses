//! D-0 contract tests: the shared word-expansion facade (user ruling 2026-11-29,
//! "quoting / double quotes / variable expansion / cwd / globs are handled ONCE").
//!
//! Written by an independent test author (not the implementer). RED until
//! `crates/blastguard/src/detect/ast/expand.rs` exists and is re-exported as
//! `blastguard::detect::expand`.
//!
//! # API contract (the implementer must provide exactly this surface)
//!
//! Module `crates/blastguard/src/detect/ast/expand.rs`, a thin facade over the
//! existing brush-parser AST + `eval.rs` / `eval/words.rs` / `eval/cwd.rs`
//! (no new unquote code, no verdict change, brush-core NOT used). Because
//! `detect::ast` is `pub(crate)`, the module must be declared `pub mod expand;`
//! inside `ast/mod.rs` and re-exported with `pub use ast::expand;` in
//! `src/detect.rs`, so the public path is `blastguard::detect::expand`.
//!
//! ```ignore
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub enum WordVal {
//!     /// Fully determined text (quotes, escapes, $'..', bound vars, ~/$HOME/$TMPDIR resolved).
//!     Known(String),
//!     /// The text alone cannot give a value: glob, brace, $(..)/backticks,
//!     /// arithmetic, parameter operator, eval/source/function-derived, <(..).
//!     Complex(Complexity),
//!     /// A $NAME (or cd target / ~user) that is neither bound on the line nor in the hook env.
//!     Undetermined(EnvGap),
//! }
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum Complexity { Glob, Brace, CommandSubst, Arith, ParamOp, ProcSubst, Derived }
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct EnvGap { /* implementer's choice, e.g. the unbound name; tests never look inside */ }
//!
//! #[derive(Debug, Clone, Default)]
//! pub struct HookEnv {
//!     pub home: Option<String>,   // $HOME / ~ ; None => Undetermined. Not an absolute path => Undetermined
//!     pub tmpdir: Option<String>, // $TMPDIR ; None => Undetermined
//!     pub cwd: Option<String>,    // the hook's cwd; None => cwd is Undetermined when no cd applies
//!     /// CDPATH, taken ONLY from here (leader ruling 2026-11-29): the facade never reads the
//!     /// process environment. Some(non-empty) => a relative `cd` has an Undetermined cwd;
//!     /// None (or empty) => `cd sub` is Known(<cwd>/sub).
//!     pub cdpath: Option<String>,
//! }
//!
//! # Binding / opacity rulings (2026-11-29, from the independent verifier)
//!
//! * `declare F=/x` / `readonly F=/x` (plain, no option) bind F to Known("/x") -- that is real
//!   bash. Only the OPTION forms (`declare -n/-i/-a/-A/...`, `export -n`, ...) are Derived.
//! * A function definition whose name shadows a modelled builtin (cd, pushd, popd, export,
//!   declare, readonly, local, unset, source, `.`, eval, printf, read) makes every later use
//!   of that name opaque: cwd Undetermined, no Known bindings made by it. An unrelated
//!   function name changes nothing.
//! * `{NAME}>`, `{NAME}<`, `{NAME}>>`, `{NAME}<>` redirect words rebind NAME (bash 4.1+/zsh
//!   assign an fd number): a later `$NAME` is not Known.
//! * A line whose integer-attribute arithmetic (`declare -i n; n='a[$(cmd)]'`) could hide a
//!   command stays `Err` (fail-closed, as on the legacy path); the facade must not skip it.
//! * `. "$HOME/.cargo/env"` keeps bindings (user ruling r21, a stated exception).
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct SimpleCmd {
//!     /// argv[0] is the command word. Empty for assignment-only / redirect-only commands.
//!     pub argv: Vec<WordVal>,
//!     /// Tracked cwd: Known(hook cwd) when no cd applies; Known(abs path) after a literal
//!     /// `cd`/`pushd` that cannot have failed (`&&`); otherwise Undetermined (never guessed).
//!     pub cwd: WordVal,
//!     /// Path-like redirect targets (`>`, `>>`, `<`, ...) in source order, AS WRITTEN: not joined
//!     /// to `cwd` (the consumer joins). `2>&1`-style fd targets and heredocs are NOT listed.
//!     pub redirect_targets: Vec<WordVal>,
//! }
//!
//! /// Commands in execution order, flat (subshell / group / for-body / if-branch commands all
//! /// appear; `for v in a b` yields its body once per literal item with `v` bound). A parse
//! /// failure is `Err` -- NEVER `Ok(vec![])` (an empty list reads as "nothing to check").
//! pub fn expand_command(src: &str, env: &HookEnv) -> Result<Vec<SimpleCmd>, ExpandError>;
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct ExpandError { /* reason */ }
//! ```
//!
//! # Granularity of the table
//!
//! One row = one source line + one HookEnv preset + the name of the command to look at.
//! The harness selects every command whose `argv[0]` is `Known(<target>)`, in order, and
//! compares them 1:1 with the row's expected instances (count must match, so a missing
//! loop iteration or a dropped command fails). Per instance, `argv` is the words AFTER the
//! command name; `cwd` and `redirect_targets` are checked only when the row states them.
//! Matchers: `K(text)` exact Known; `Glob`..`Derived` exact Complex kind; `Und` any
//! Undetermined; `NotKnown` anything but Known (used where the ruling says "not Known" and
//! leaves the Complex-vs-Undetermined split open); `Any` unchecked.
//!
//! DOES NOT PROVE: that any existing detector migrated to the facade (D-0 is facade only),
//! behaviour of the 16 per-file unquote functions, or verdict changes (there must be none).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use blastguard::detect::expand::{expand_command, Complexity, EnvGap, HookEnv, WordVal};

// ------------------------------------------------------------------ harness

#[derive(Clone, Copy, Debug)]
enum M {
    K(&'static str),
    Glob,
    Brace,
    Cmd,
    Arith,
    Param,
    Proc,
    Derived,
    Und,
    NotKnown,
    Any,
}

impl M {
    fn ok(self, v: &WordVal) -> bool {
        match (self, v) {
            (M::Any, _) => true,
            (M::K(s), WordVal::Known(t)) => s == t,
            (M::Glob, WordVal::Complex(Complexity::Glob)) => true,
            (M::Brace, WordVal::Complex(Complexity::Brace)) => true,
            (M::Cmd, WordVal::Complex(Complexity::CommandSubst)) => true,
            (M::Arith, WordVal::Complex(Complexity::Arith)) => true,
            (M::Param, WordVal::Complex(Complexity::ParamOp)) => true,
            (M::Proc, WordVal::Complex(Complexity::ProcSubst)) => true,
            (M::Derived, WordVal::Complex(Complexity::Derived)) => true,
            (M::Und, WordVal::Undetermined(_)) => true,
            (M::NotKnown, v) => !matches!(v, WordVal::Known(_)),
            _ => false,
        }
    }
}

#[derive(Clone)]
struct Inst {
    argv: Vec<M>,
    cwd: M,
    redirs: Option<Vec<M>>,
}

fn i(argv: &[M]) -> Inst {
    Inst {
        argv: argv.to_vec(),
        cwd: M::Any,
        redirs: None,
    }
}
impl Inst {
    fn cwd(mut self, m: M) -> Self {
        self.cwd = m;
        self
    }
    fn r(mut self, rs: &[M]) -> Self {
        self.redirs = Some(rs.to_vec());
        self
    }
}

#[derive(Clone, Copy)]
enum E {
    Full,
    NoHome,
    RelHome,
    NoTmp,
    NoCwd,
    Cdpath,
}

fn env_of(e: E) -> HookEnv {
    let mut h = HookEnv {
        home: Some("/home/u".into()),
        tmpdir: Some("/var/tmp/t".into()),
        cwd: Some("/work".into()),
        cdpath: None,
    };
    match e {
        E::Full => {}
        E::Cdpath => h.cdpath = Some("/elsewhere:/more".into()),
        E::NoHome => h.home = None,
        E::RelHome => h.home = Some("rel/home".into()),
        E::NoTmp => h.tmpdir = None,
        E::NoCwd => h.cwd = None,
    }
    h
}

struct Row {
    name: &'static str,
    src: &'static str,
    env: E,
    target: &'static str,
    want: Vec<Inst>,
}

fn row(name: &'static str, src: &'static str, target: &'static str, want: Vec<Inst>) -> Row {
    Row {
        name,
        src,
        env: E::Full,
        target,
        want,
    }
}
fn rowe(
    name: &'static str,
    env: E,
    src: &'static str,
    target: &'static str,
    want: Vec<Inst>,
) -> Row {
    Row {
        name,
        src,
        env,
        target,
        want,
    }
}

fn run(rows: Vec<Row>) {
    let mut fails: Vec<String> = Vec::new();
    for r in &rows {
        assert!(
            !r.want.is_empty(),
            "row {} expects no instance: vacuous",
            r.name
        );
        let cmds = match expand_command(r.src, &env_of(r.env)) {
            Ok(c) => c,
            Err(e) => {
                fails.push(format!("[{}] {:?}: unexpected Err({e:?})", r.name, r.src));
                continue;
            }
        };
        let got: Vec<_> = cmds
            .iter()
            .filter(|c| matches!(c.argv.first(), Some(WordVal::Known(n)) if n == r.target))
            .collect();
        if got.len() != r.want.len() {
            fails.push(format!(
                "[{}] {:?}: {} instance(s) of `{}`, want {}; all cmds: {:?}",
                r.name,
                r.src,
                got.len(),
                r.target,
                r.want.len(),
                cmds
            ));
            continue;
        }
        for (n, (g, w)) in got.iter().zip(&r.want).enumerate() {
            let args = &g.argv[1..];
            let argv_ok =
                args.len() == w.argv.len() && args.iter().zip(&w.argv).all(|(v, m)| m.ok(v));
            if !argv_ok {
                fails.push(format!(
                    "[{}] {:?} inst {n}: argv {:?}, want {:?}",
                    r.name, r.src, args, w.argv
                ));
            }
            if !w.cwd.ok(&g.cwd) {
                fails.push(format!(
                    "[{}] {:?} inst {n}: cwd {:?}, want {:?}",
                    r.name, r.src, g.cwd, w.cwd
                ));
            }
            if let Some(rs) = &w.redirs {
                let ok = g.redirect_targets.len() == rs.len()
                    && g.redirect_targets.iter().zip(rs).all(|(v, m)| m.ok(v));
                if !ok {
                    fails.push(format!(
                        "[{}] {:?} inst {n}: redirects {:?}, want {:?}",
                        r.name, r.src, g.redirect_targets, rs
                    ));
                }
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} failing row(s):\n{}",
        fails.len(),
        fails.join("\n")
    );
}

use M::*;

// ------------------------------------------------------------------ tables

fn known_rows() -> Vec<Row> {
    vec![
        row("k01_plain", "rm /tmp/x", "rm", vec![i(&[K("/tmp/x")])]),
        row(
            "k02_flags",
            "rm -rf /tmp/x",
            "rm",
            vec![i(&[K("-rf"), K("/tmp/x")])],
        ),
        row(
            "k03_single_quotes_one_word",
            "rm '/tmp/a b'",
            "rm",
            vec![i(&[K("/tmp/a b")])],
        ),
        row(
            "k04_double_quotes_one_word",
            r#"rm "/tmp/a b""#,
            "rm",
            vec![i(&[K("/tmp/a b")])],
        ),
        row(
            "k05_backslash_space",
            r"rm /tmp/a\ b",
            "rm",
            vec![i(&[K("/tmp/a b")])],
        ),
        row(
            "k06_ansi_c_tab",
            r"rm $'/tmp/a\tb'",
            "rm",
            vec![i(&[K("/tmp/a\tb")])],
        ),
        row(
            "k07_ansi_c_hex",
            r"rm $'\x2ftmp\x2fx'",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "k08_concat_quote_kinds",
            r#"rm 'a'"b"c"#,
            "rm",
            vec![i(&[K("abc")])],
        ),
        row("k09_empty_string", r#"rm """#, "rm", vec![i(&[K("")])]),
        row(
            "k10_two_quoted_words",
            r#"rm "a b" c"#,
            "rm",
            vec![i(&[K("a b"), K("c")])],
        ),
        row(
            "k11_single_quoted_var_is_literal",
            "rm '$HOME'",
            "rm",
            vec![i(&[K("$HOME")])],
        ),
        row(
            "k12_escaped_dollar_in_dq",
            r#"rm "\$HOME""#,
            "rm",
            vec![i(&[K("$HOME")])],
        ),
        row(
            "k13_escaped_dq_in_dq",
            r#"rm "a\"b""#,
            "rm",
            vec![i(&[K("a\"b")])],
        ),
        row(
            "k14_quoted_tilde_literal",
            r#"rm "~/x""#,
            "rm",
            vec![i(&[K("~/x")])],
        ),
        row(
            "k15_escaped_star_is_literal",
            r"rm \*",
            "rm",
            vec![i(&[K("*")])],
        ),
        row(
            "k16_dq_star_is_literal",
            r#"rm "*""#,
            "rm",
            vec![i(&[K("*")])],
        ),
        row("k17_sq_star_is_literal", "rm '*'", "rm", vec![i(&[K("*")])]),
        row(
            "k18_dq_glob_text",
            r#"rm "*.c""#,
            "rm",
            vec![i(&[K("*.c")])],
        ),
        row(
            "k19_dq_brace_literal",
            r#"rm "{a,b}""#,
            "rm",
            vec![i(&[K("{a,b}")])],
        ),
        row(
            "k20_sq_cmdsubst_literal",
            "rm '$(x)'",
            "rm",
            vec![i(&[K("$(x)")])],
        ),
        row(
            "k21_escaped_question",
            r"rm a\?b",
            "rm",
            vec![i(&[K("a?b")])],
        ),
    ]
}

fn complex_rows() -> Vec<Row> {
    vec![
        row("c01_glob_star", "rm *", "rm", vec![i(&[Glob])]),
        row("c02_glob_suffix", "rm a*", "rm", vec![i(&[Glob])]),
        row("c03_glob_question", "rm ?x", "rm", vec![i(&[Glob])]),
        row("c04_glob_class", "rm [ab]x", "rm", vec![i(&[Glob])]),
        row("c05_glob_path", "rm /tmp/*.log", "rm", vec![i(&[Glob])]),
        row(
            "c06_glob_partly_quoted",
            r#"rm "a"*"#,
            "rm",
            vec![i(&[Glob])],
        ),
        row("c07_brace_list", "rm {a,b}", "rm", vec![i(&[Brace])]),
        row("c08_brace_range", "rm x{1..3}", "rm", vec![i(&[Brace])]),
        row("c09_cmdsubst", "rm $(echo x)", "rm", vec![i(&[Cmd])]),
        row(
            "c10_cmdsubst_quoted",
            r#"rm "$(echo x)""#,
            "rm",
            vec![i(&[Cmd])],
        ),
        row("c11_backticks", "rm `echo x`", "rm", vec![i(&[Cmd])]),
        row("c12_arith", "rm $((1+2))", "rm", vec![i(&[Arith])]),
        row(
            "c13_param_default_unbound",
            "rm ${x:-y}",
            "rm",
            vec![i(&[Param])],
        ),
        row(
            "c14_param_default_quoted",
            r#"rm "${x:-y}""#,
            "rm",
            vec![i(&[Param])],
        ),
        row(
            "c15_param_op_even_if_bound",
            "F=/tmp/x; rm ${F:-/z}",
            "rm",
            vec![i(&[Param])],
        ),
        row(
            "c16_param_strip",
            "F=/tmp/x/y; rm ${F%/*}",
            "rm",
            vec![i(&[Param])],
        ),
        row("c17_procsub", "cat <(ls)", "cat", vec![i(&[Proc])]),
        row(
            "c18_eval_derived",
            r#"eval "F=/tmp/x"; rm $F"#,
            "rm",
            vec![i(&[Derived])],
        ),
        row(
            "c19_source_derived",
            "source ./env.sh; rm $F",
            "rm",
            vec![i(&[Derived])],
        ),
        // c20_function_derived moved to `c20_function_derived_is_err` (the table harness
        // cannot express Err): leader ruling 2026-11-29, ruling 4 -- no skip of the int check.
    ]
}

/// c20 (was `Derived`): `setf() { F=/tmp/x; }; setf; rm $F`. Leader ruling 2026-11-29
/// (ruling 4: no skip of the integer-attribute check): the function body is evaluated in an
/// opaque state, so the assignment goes through the int-arith check and the line is `Err`.
/// Err is fail-closed and stricter than Derived, so it is accepted.
#[test]
fn c20_function_derived_is_err() {
    let src = "setf() { F=/tmp/x; }; setf; rm $F";
    let got = expand_command(src, &env_of(E::Full));
    assert!(got.is_err(), "{src:?} must be Err, got {got:?}");
}

fn undetermined_rows() -> Vec<Row> {
    vec![
        row("u01_unbound", "rm $UNSET", "rm", vec![i(&[Und])]),
        row(
            "u02_unbound_in_dq_path",
            r#"rm "$UNSET/x""#,
            "rm",
            vec![i(&[Und])],
        ),
        row("u03_braced_unbound", "rm ${UNSET}", "rm", vec![i(&[Und])]),
        row(
            "u04_path_not_in_hook_env",
            "rm $PATH",
            "rm",
            vec![i(&[Und])],
        ),
        row("u05_dynamic_var", "rm $RANDOM", "rm", vec![i(&[Und])]),
        row("u06_positional", "rm $1", "rm", vec![i(&[Und])]),
        rowe(
            "u07_home_absent_dollar",
            E::NoHome,
            "rm $HOME/x",
            "rm",
            vec![i(&[Und])],
        ),
        rowe(
            "u08_home_absent_tilde",
            E::NoHome,
            "rm ~/x",
            "rm",
            vec![i(&[Und])],
        ),
        rowe(
            "u09_home_relative",
            E::RelHome,
            "rm ~/x",
            "rm",
            vec![i(&[Und])],
        ),
        rowe(
            "u10_tmpdir_absent",
            E::NoTmp,
            "rm $TMPDIR/x",
            "rm",
            vec![i(&[Und])],
        ),
        row("u11_tilde_user", "rm ~other/x", "rm", vec![i(&[NotKnown])]),
        row(
            "u12_unset_after_bind",
            "F=/tmp/x; unset F; rm $F",
            "rm",
            vec![i(&[Und])],
        ),
    ]
}

fn hook_env_rows() -> Vec<Row> {
    vec![
        row("h01_tilde", "rm ~/x", "rm", vec![i(&[K("/home/u/x")])]),
        row(
            "h02_dollar_home",
            "rm $HOME/x",
            "rm",
            vec![i(&[K("/home/u/x")])],
        ),
        row(
            "h03_dq_home",
            r#"rm "$HOME/x""#,
            "rm",
            vec![i(&[K("/home/u/x")])],
        ),
        row(
            "h04_braced_home_no_operator",
            r#"rm "${HOME}/x""#,
            "rm",
            vec![i(&[K("/home/u/x")])],
        ),
        row(
            "h05_tmpdir",
            "rm $TMPDIR/x",
            "rm",
            vec![i(&[K("/var/tmp/t/x")])],
        ),
        row(
            "h06_braced_tmpdir",
            r#"rm "${TMPDIR}/x""#,
            "rm",
            vec![i(&[K("/var/tmp/t/x")])],
        ),
        row(
            "h07_rebind_home_on_line",
            "export HOME=/evil; rm $HOME/x",
            "rm",
            vec![i(&[K("/evil/x")])],
        ),
        row("h08_bare_tilde", "rm ~", "rm", vec![i(&[K("/home/u")])]),
    ]
}

fn binding_rows() -> Vec<Row> {
    vec![
        row(
            "b01_assign_semicolon",
            "F=/tmp/x; rm $F",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b02_assign_and_dq",
            r#"F=/tmp/x && rm "$F""#,
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b03_export_and",
            r#"export F=/tmp/x && rm "$F""#,
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b04_export_semicolon",
            "export F=/tmp/x; rm $F",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b05_newline",
            "F=/tmp/x\nrm $F",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b06_chain_binding",
            "A=/a; B=$A/b; rm $B",
            "rm",
            vec![i(&[K("/a/b")])],
        ),
        row(
            "b07_rebind_last_wins",
            "F=/a; F=/b; rm $F",
            "rm",
            vec![i(&[K("/b")])],
        ),
        row(
            "b08_bound_with_space_quoted_use",
            r#"F="/tmp/a b"; rm "$F""#,
            "rm",
            vec![i(&[K("/tmp/a b")])],
        ),
        row(
            "b09_bound_with_space_unquoted_splits",
            r#"F="/tmp/a b"; rm $F"#,
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "b10_bound_star_unquoted_globs",
            "F='*'; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "b11_bound_star_quoted_literal",
            r#"F='*'; rm "$F""#,
            "rm",
            vec![i(&[K("*")])],
        ),
        row(
            "b12_prefix_assign_not_in_own_argv",
            "F=/tmp/x rm $F",
            "rm",
            vec![i(&[Und])],
        ),
        row(
            "b13_for_literal_list",
            "for f in a b; do rm $f; done",
            "rm",
            vec![i(&[K("a")]), i(&[K("b")])],
        ),
        row(
            "b14_for_literal_list_dq_join",
            r#"for f in a b; do rm "$f/x"; done"#,
            "rm",
            vec![i(&[K("a/x")]), i(&[K("b/x")])],
        ),
        row(
            "b15_for_glob_list",
            r#"for f in *.c; do rm "$f"; done"#,
            "rm",
            vec![i(&[Glob])],
        ),
        row(
            "b16_for_cmdsubst_list",
            "for f in $(ls); do rm $f; done",
            "rm",
            vec![i(&[Cmd])],
        ),
        row(
            "b17_group_same_shell",
            "{ F=/tmp/x; }; rm $F",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b18_subshell_binding_visible_inside",
            "(F=/tmp/x; rm $F)",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
        row(
            "b19_subshell_does_not_leak",
            "(F=/tmp/x); rm $F",
            "rm",
            vec![i(&[Und])],
        ),
        row(
            "b20_cmdsubst_does_not_leak",
            "x=$(F=/tmp/x); rm $F",
            "rm",
            vec![i(&[Und])],
        ),
        row(
            "b21_if_binding_not_known",
            "if true; then F=/tmp/x; fi; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "b22_and_rhs_binding_not_known",
            "cmd && F=/tmp/x; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "b23_or_rhs_binding_not_known",
            "true || F=/tmp/x; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "b24_binding_used_inside_if_branch",
            "F=/tmp/x; if true; then rm $F; fi",
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
    ]
}

fn cwd_rows() -> Vec<Row> {
    vec![
        row(
            "w01_no_cd_is_hook_cwd",
            "rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/work"))],
        ),
        rowe(
            "w02_no_cd_no_hook_cwd",
            E::NoCwd,
            "rm a",
            "rm",
            vec![i(&[K("a")]).cwd(Und)],
        ),
        row(
            "w03_cd_and",
            "cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
        row(
            "w04_relative_cd_joins",
            "cd /a && cd b && rm x",
            "rm",
            vec![i(&[K("x")]).cwd(K("/a/b"))],
        ),
        row(
            "w05_cd_dq_literal",
            r#"cd "/tmp/a b" && rm x"#,
            "rm",
            vec![i(&[K("x")]).cwd(K("/tmp/a b"))],
        ),
        row(
            "w06_cd_unbound_undetermined",
            r#"cd "$UNSET" && rm x"#,
            "rm",
            vec![i(&[K("x")]).cwd(Und)],
        ),
        row(
            "w07_cd_home",
            "cd $HOME && rm x",
            "rm",
            vec![i(&[K("x")]).cwd(K("/home/u"))],
        ),
        row(
            "w08_cd_bound_var",
            "D=/tmp/w && cd $D && rm x",
            "rm",
            vec![i(&[K("x")]).cwd(K("/tmp/w"))],
        ),
        row(
            "w09_pushd_and",
            "pushd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
        row(
            "w10_cd_semicolon_may_have_failed",
            "cd /tmp/x; rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "w11_cd_dotdot_not_normalised",
            "cd /a/b && cd .. && rm x",
            "rm",
            vec![i(&[K("x")]).cwd(NotKnown)],
        ),
        row(
            "w12_cd_does_not_leak_from_subshell",
            "(cd /tmp/x) && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/work"))],
        ),
        row(
            "w13_cwd_tracked_per_instance",
            "cd /a && rm x && cd /b && rm y",
            "rm",
            vec![i(&[K("x")]).cwd(K("/a")), i(&[K("y")]).cwd(K("/b"))],
        ),
        row(
            "w14_cd_dash_undetermined",
            "cd - && rm x",
            "rm",
            vec![i(&[K("x")]).cwd(NotKnown)],
        ),
    ]
}

fn redirect_rows() -> Vec<Row> {
    vec![
        row(
            "r01_literal_target",
            "echo x > /tmp/out",
            "echo",
            vec![i(&[K("x")]).r(&[K("/tmp/out")])],
        ),
        row(
            "r02_append_sq_space",
            "echo x >> '/tmp/a b'",
            "echo",
            vec![i(&[K("x")]).r(&[K("/tmp/a b")])],
        ),
        row(
            "r03_bound_var_dq",
            r#"F=/tmp/x; echo x > "$F""#,
            "echo",
            vec![i(&[K("x")]).r(&[K("/tmp/x")])],
        ),
        row(
            "r04_unbound_var",
            "echo x > $UNSET",
            "echo",
            vec![i(&[K("x")]).r(&[Und])],
        ),
        row(
            "r05_unbound_var_dq",
            r#"echo x > "$UNSET""#,
            "echo",
            vec![i(&[K("x")]).r(&[Und])],
        ),
        row(
            "r06_cmdsubst_target",
            "echo x > $(mktemp)",
            "echo",
            vec![i(&[K("x")]).r(&[Cmd])],
        ),
        row(
            "r07_glob_target_not_known",
            "echo x > *.txt",
            "echo",
            vec![i(&[K("x")]).r(&[NotKnown])],
        ),
        row(
            "r08_input_redirect_listed",
            r#"F=/tmp/in; cat < "$F""#,
            "cat",
            vec![i(&[]).r(&[K("/tmp/in")])],
        ),
        row(
            "r09_two_targets_in_order",
            "echo x > /tmp/a 2> /tmp/b",
            "echo",
            vec![i(&[K("x")]).r(&[K("/tmp/a"), K("/tmp/b")])],
        ),
        row(
            "r10_fd_dup_not_a_path",
            "echo x 2>&1",
            "echo",
            vec![i(&[K("x")]).r(&[])],
        ),
        row(
            "r11_target_as_written_not_joined_to_cwd",
            "cd /tmp/w && echo x > f",
            "echo",
            vec![i(&[K("x")]).cwd(K("/tmp/w")).r(&[K("f")])],
        ),
        rowe(
            "r12_home_in_target",
            E::Full,
            "echo x > ~/f",
            "echo",
            vec![i(&[K("x")]).r(&[K("/home/u/f")])],
        ),
    ]
}

// ------------------------------------------------------------------ tests

#[test]
fn known_forms() {
    run(known_rows());
}
#[test]
fn complex_kinds() {
    run(complex_rows());
}
#[test]
fn undetermined_forms() {
    run(undetermined_rows());
}
#[test]
fn hook_env_values() {
    run(hook_env_rows());
}
#[test]
fn same_line_bindings() {
    run(binding_rows());
}
#[test]
fn cwd_tracking() {
    run(cwd_rows());
}
/// Round-2 rows from the independent verifier (FO-1, FO-2, CDPATH, declare doc, r21).
fn round2_rows() -> Vec<Row> {
    vec![
        // FO-1: function definitions shadowing a modelled builtin make later uses opaque.
        row(
            "x01_fn_shadows_cd",
            "cd(){ :; }; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "x02_fn_shadows_pushd",
            "pushd(){ :; }; pushd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "x03_fn_shadows_export",
            "export(){ :; }; export F=/x && rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        // control: an unrelated function name changes nothing
        row(
            "x04_control_unrelated_fn",
            "f(){ :; }; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
        // FO-2: {NAME}> style redirects rebind NAME
        row(
            "x05_brace_fd_redirect_out",
            "F=/tmp/x; echo hi {F}>/tmp/o; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "x06_brace_fd_redirect_in",
            "F=/tmp/x; cat {F}</tmp/o; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        row(
            "x07_brace_fd_redirect_append",
            "F=/tmp/x; echo hi {F}>>/tmp/o; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        // CDPATH comes only from HookEnv.cdpath
        rowe(
            "x08_cdpath_set_relative_cd",
            E::Cdpath,
            "cd sub && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(Und)],
        ),
        rowe(
            "x09_cdpath_unset_relative_cd",
            E::Full,
            "cd sub && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/work/sub"))],
        ),
        // plain declare / readonly bind Known (real bash); option forms are not Known
        row(
            "x10_declare_plain_known",
            "declare F=/x; rm $F",
            "rm",
            vec![i(&[K("/x")])],
        ),
        row(
            "x11_readonly_plain_known",
            "readonly F=/x; rm $F",
            "rm",
            vec![i(&[K("/x")])],
        ),
        row(
            "x12_declare_nameref_option_not_known",
            "declare -n F=/x; rm $F",
            "rm",
            vec![i(&[NotKnown])],
        ),
        // r21: the stated exception -- sourcing the cargo env keeps bindings
        row(
            "x13_r21_cargo_env_source_keeps_bindings",
            r#"F=/tmp/x; . "$HOME/.cargo/env"; rm $F"#,
            "rm",
            vec![i(&[K("/tmp/x")])],
        ),
    ]
}

/// Round-3 (leader rulings 2026-11-29). FO-3: a shadowed builtin name makes the state opaque
/// AND keeps every check the builtin would run (the stricter of the two); the shadow never
/// removes a check. Each line below hides a command in a subscript and must stay `Err`.
#[test]
fn fo3_shadowed_builtin_keeps_its_checks_err() {
    let env = env_of(E::Full);
    let mut fails = Vec::new();
    for (name, src) in [
        (
            "y01_shadow_in_fn_body_unset",
            "g(){ unset(){ :; }; }; unset 'a[$(touch /tmp/p)]'; ls",
        ),
        (
            "y02_shadow_in_subshell_let",
            "(let(){ :; }); let 'x[$(touch /tmp/p)]'",
        ),
        (
            "y03_shadow_after_andand_unset",
            "false && unset(){ :; }; unset 'a[$(touch /tmp/p)]'",
        ),
        (
            "y04_shadow_declare_in_subshell",
            "(declare(){ :; }; declare -i n='a[$(touch /tmp/p)]')",
        ),
    ] {
        let got = expand_command(src, &env);
        if got.is_ok() {
            fails.push(format!("[{name}] {src:?} must be Err, got {got:?}"));
        }
    }
    assert!(
        fails.is_empty(),
        "{} failing:\n{}",
        fails.len(),
        fails.join("\n")
    );
}

/// Round-3 FO-1 remainder: after eval / source / `.` (except the r21 cargo-env exception) /
/// alias / `shopt -s expand_aliases`, any builtin name may be shadowed, so a later cd has an
/// Undetermined cwd.
fn round3_rows() -> Vec<Row> {
    vec![
        row(
            "z01_eval_may_define_cd",
            "eval 'cd(){ :; }'; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "z02_source_may_define_cd",
            "source ./x.sh; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "z03_alias_cd",
            "shopt -s expand_aliases; alias cd=:; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        // control: the r21 exception keeps cwd tracking
        row(
            "z04_control_r21_cargo_env_then_cd",
            r#". "$HOME/.cargo/env"; cd /tmp/x && rm a"#,
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
    ]
}

#[test]
fn round3_shadow_rows() {
    run(round3_rows());
}

/// Round-4 (leader ruling 2026-11-29): invert the taint. ANY cause that makes the state opaque
/// other than defining a function in the line text (function call, eval, source, trap, enable,
/// anything through make_opaque) also sets "builtins may be shadowed". Only the r21
/// `. "$HOME/.cargo/env"` is exempt. After such a cause, a later cd's cwd is not Known.
fn round4_rows() -> Vec<Row> {
    vec![
        row(
            "q01_fn_calls_eval_defines_cd",
            r#"g(){ eval "$1"; }; g 'cd(){ :; }'; cd /tmp/x && rm a"#,
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "q02_any_function_call",
            "g(){ :; }; g; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "q03_enable_n_cd",
            "enable -n cd; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "q04_trap_defines_cd",
            "trap 'cd(){ :; }' DEBUG; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        // controls: stay Known
        row(
            "q05_control_echo_then_cd",
            "echo hi; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
        row(
            "q06_control_fn_definition_only",
            "f(){ :; }; cd /tmp/x && rm a",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
    ]
}

#[test]
fn round4_taint_inversion_rows() {
    run(round4_rows());
}

/// Round-5 (verifier FO-7/8/8b/9, 2026-11-29): the shadow taint must reach function BODIES
/// that run later, loop iterations, and `export`/`declare -i` interplay.
fn round5_rows() -> Vec<Row> {
    vec![
        // FO-8: a body's cd runs after eval defined a shadowing cd.
        row(
            "r01_fo8_fn_body_cd_after_eval_shadow",
            "g(){ cd /tmp/x && rm a; }; eval 'cd(){ :; }'; g",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        // FO-8b: same, with the shadow defined directly in the line text after g.
        row(
            "r02_fo8b_fn_body_cd_after_later_shadow",
            "g(){ cd /tmp/x && rm a; }; cd(){ :; }; g",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        // FO-7: shadow tainted inside a later loop iteration reaches the earlier cd.
        row(
            "r04_fo7_loop_shadow_via_eval",
            r#"while c; do cd /tmp/x && rm a; cd /; g(){ eval "$1"; }; g 'cd(){ :; }'; done"#,
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        // controls
        row(
            "r05_control_fn_body_cd_no_shadow",
            "g(){ cd /tmp/x && rm a; }; g",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
        row(
            "r06_control_trusted_local_redirect",
            r#"f(){ local P=/tmp/x/o; echo hi > "$P"; }; f"#,
            "echo",
            vec![i(&[K("hi")]).r(&[K("/tmp/x/o")])],
        ),
    ]
}

#[test]
fn round5_rows_table() {
    run(round5_rows());
}

/// Round-6 (verifier FO-10, 2026-11-29): a function call that does not go through a literal
/// name (eval'd call, trap handler, `$h` indirection) must still carry the shadow taint into
/// the body. Each of s01-s03 was run in bash: the body's `cd` is the shadow, cwd stays put.
fn round6_rows() -> Vec<Row> {
    vec![
        row(
            "s01_eval_defines_shadow_and_calls_g",
            "g(){ cd /tmp/x && rm a; }; eval 'cd(){ :; }; g'",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        row(
            "s02_trap_calls_g_after_eval_shadow",
            "g(){ cd /tmp/x && rm a; }; trap g EXIT; eval 'cd(){ :; }'",
            "rm",
            vec![i(&[K("a")]).cwd(NotKnown)],
        ),
        // s03 (`$h` indirect call) is a separate test below: Err is an accepted result.
        // controls (same lines as r05 / r06; names differ so the unique-name guard holds)
        row(
            "s04_control_r05_fn_body_cd_no_shadow",
            "g(){ cd /tmp/x && rm a; }; g",
            "rm",
            vec![i(&[K("a")]).cwd(K("/tmp/x"))],
        ),
        row(
            "s05_control_r06_trusted_local_redirect",
            r#"f(){ local P=/tmp/x/o; echo hi > "$P"; }; f"#,
            "echo",
            vec![i(&[K("hi")]).r(&[K("/tmp/x/o")])],
        ),
    ]
}

#[test]
fn round6_indirect_call_taint_rows() {
    run(round6_rows());
}

/// s03 (leader ruling 2026-11-29): `g(){ cd /tmp/x && rm a; }; h=g; eval 'cd(){ :; }'; $h`.
/// Accepted: `Err` (fail-closed; callers resolve it to the restrictive side), OR Ok where
/// every `rm a` instance's cwd is not Known. NOTE: the Err observed today comes from the
/// arithmetic path (`h=g` treated as a possible integer-attribute value: "arithmetic on a
/// value not determined by the text"), NOT from the shadow taint reaching the body.
#[test]
fn s03_indirect_call_via_var_err_or_cwd_not_known() {
    let src = "g(){ cd /tmp/x && rm a; }; h=g; eval 'cd(){ :; }'; $h";
    match expand_command(src, &env_of(E::Full)) {
        Err(_) => {}
        Ok(cmds) => {
            for c in &cmds {
                let is_rm = matches!(c.argv.first(), Some(WordVal::Known(n)) if n == "rm");
                assert!(
                    !is_rm || !matches!(c.cwd, WordVal::Known(_)),
                    "{src:?}: rm cwd must not be Known, got {:?}",
                    c.cwd
                );
            }
        }
    }
}

/// r03 FO-9: `(export(){ :; })` shadows only inside the subshell, so the later `export` in
/// `g` is the real builtin, and with `declare -i n` bash evaluates the subscript's `$(..)`
/// (verified: it runs). Must be Err (fail-closed), never Known.
#[test]
fn r03_fo9_export_into_int_var_runs_subscript_err() {
    let src = "(export(){ :; }); g(){ export n='a[$(touch /tmp/p)]'; }; declare -i n; g";
    let got = expand_command(src, &env_of(E::Full));
    assert!(got.is_err(), "{src:?} must be Err, got {got:?}");
}

#[test]
fn round2_verifier_rows() {
    run(round2_rows());
}

/// Fail-closed: integer-attribute arithmetic can run a command (`n='a[$(cmd)]'` under
/// `declare -i`); the facade must return Err, not skip the check.
#[test]
fn integer_attr_arith_hiding_command_is_err() {
    let src = "declare -i n; n='a[$(touch /tmp/p)]'; rm x";
    let got = expand_command(src, &env_of(E::Full));
    assert!(got.is_err(), "{src:?} must be Err, got {got:?}");
}

#[test]
fn redirect_targets() {
    run(redirect_rows());
}

/// A parse failure is an error, never an empty command list (empty reads as "nothing to check").
#[test]
fn unparseable_input_is_err_not_empty() {
    let env = env_of(E::Full);
    for src in ["rm \"unterminated", "rm $(", "if true; then rm x"] {
        assert!(
            expand_command(src, &env).is_err(),
            "{src:?} must be Err, got {:?}",
            expand_command(src, &env)
        );
    }
}

/// `EnvGap` is a nameable public type carried by `Undetermined`.
#[test]
fn undetermined_carries_envgap() {
    let cmds = expand_command("rm $UNSET", &env_of(E::Full)).expect("parses");
    let rm = cmds
        .iter()
        .find(|c| matches!(c.argv.first(), Some(WordVal::Known(n)) if n == "rm"))
        .expect("rm present");
    let gap: &EnvGap = match &rm.argv[1] {
        WordVal::Undetermined(g) => g,
        other => panic!("want Undetermined, got {other:?}"),
    };
    let _ = gap.clone();
}

/// Table-size guard: the ruling asked for >= 40 rows; unique names so a row cannot silently shadow another.
#[test]
fn table_has_at_least_40_unique_rows() {
    let all: Vec<Row> = [
        known_rows(),
        complex_rows(),
        undetermined_rows(),
        hook_env_rows(),
        binding_rows(),
        cwd_rows(),
        redirect_rows(),
        round2_rows(),
        round3_rows(),
        round4_rows(),
        round5_rows(),
        round6_rows(),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert!(all.len() >= 40, "only {} rows", all.len());
    let mut names: Vec<_> = all.iter().map(|r| r.name).collect();
    names.sort_unstable();
    let n = names.len();
    names.dedup();
    assert_eq!(n, names.len(), "duplicate row names");
}
