//! The "program file is trusted" judgement of the B.5 layer: git-tracked and
//! unmodified ([`tracked_unmodified`]) or driver-trusted ([`driver_trusted`]),
//! with the line-write and injecting-variable checks they share. Split out of
//! `b5.rs` (pure move, no behaviour change) to keep that file under the
//! file-growth limit.

use super::{
    basename, driver_repo_script, git_probe, injects, literal, Context, SimpleCommand, Target,
    Value, DECLARERS, SYSTEM_BIN_DIRS,
};

/// A variable that [`injects`] is set anywhere on the line (prefix
/// assignment, `env NAME=V`, `export NAME=V`, an assignment-only command), or
/// a declarer has an undetermined operand.
pub(in crate::detect::ast) fn sets_injecting_var(commands: &[SimpleCommand]) -> bool {
    sets_var_where(commands, |n, _| injects(n))
}

/// [`sets_injecting_var`] with `bad(name, literal value)` deciding which
/// assignment counts (`None` value = not a literal).
pub(in crate::detect::ast) fn sets_var_where(
    commands: &[SimpleCommand],
    bad: impl Fn(&str, Option<&str>) -> bool,
) -> bool {
    commands.iter().any(|c| {
        if c.assignments.iter().any(|(n, v)| bad(n, literal(v).ok())) {
            return true;
        }
        let mut declarer = false;
        c.argv.iter().any(|w| match literal(w) {
            Ok(s) => {
                if DECLARERS.contains(&basename(s)) {
                    declarer = true;
                    return false;
                }
                declarer
                    && s.split_once('=')
                        .is_some_and(|(n, v)| bad(n.trim_start_matches('-'), Some(v)))
            }
            Err(_) => declarer,
        })
    })
}

/// For [`driver_trusted`]: an injecting variable other than a literal `PATH`
/// made only of [`SYSTEM_BIN_DIRS`] (`env -i PATH=/usr/bin:/bin …`), which
/// cannot make a command word resolve outside the system binaries.
pub(in crate::detect::ast) fn injects_beyond_system_path(name: &str, value: Option<&str>) -> bool {
    if name == "PATH" {
        return !value.is_some_and(|v| v.split(':').all(|d| SYSTEM_BIN_DIRS.contains(&d)));
    }
    injects(name)
}

/// Could any part of the line other than the run itself write the program
/// file `target` (the run's own redirects count)? The rule of
/// [`tracked_unmodified`]: commands after the run in the text are skipped only
/// when the run is top-level and the line has no loop or function.
pub(super) fn line_may_write(
    text: &str,
    commands: &[SimpleCommand],
    run_cmd: &SimpleCommand,
    run: usize,
    target: &Target<'_>,
) -> bool {
    let all = run_cmd.context != Context::TopLevel || has_loop_or_function(text);
    commands.iter().enumerate().any(|(j, c)| {
        let relevant = j == run || all || c.span.start < run_cmd.span.end;
        relevant && target.may_write(c, j == run)
    })
}

/// User ruling 2026-11-21 (「非破壊はAllow、他はDeny」, refined
/// 「またaskされてたけど、これもallowに」): in a session the hook observed as a
/// live registered `/flow` driver, the program file `path` run by
/// `commands[run]` gets no B.5 opinion when it is a regular file whose real
/// path [`crate::scope::SafeRoots::driver_trusts_program`] accepts (the
/// session scratchpad, the own worktree's `target/`), or, in EVERY session
/// (user ruling 2026-11-30, [`crate::scope::SafeRoots::trusts_program_root`]),
/// a rolled-out yukineko plugin cache `bin/` file of any version, no other part of the line may write it
/// ([`line_may_write`]) and no injecting variable is set on the line except a
/// system-only `PATH` ([`injects_beyond_system_path`]). Anything undecidable
/// is `false` (the Ask stands, and the driver session turns it into a Deny).
pub(super) fn driver_trusted(
    text: &str,
    commands: &[SimpleCommand],
    run: usize,
    path: &Value,
    scope: &crate::scope::SafeRoots,
) -> bool {
    let Value::Literal(p) = path else {
        return false;
    };
    let Some(run_cmd) = commands.get(run) else {
        return false;
    };
    let Some(hook_cwd) = scope.session_cwd() else {
        return false;
    };
    if sets_var_where(commands, injects_beyond_system_path) {
        return false;
    }
    let harness_core::verdict::Determination::Known(lex) =
        scope.lexical_absolute(p, Some(hook_cwd))
    else {
        return false;
    };
    let Some(real) = scope.resolve(&lex) else {
        return false;
    };
    match std::fs::symlink_metadata(&real) {
        Ok(m) if m.file_type().is_file() => {}
        Ok(_) | Err(_) => return false,
    }
    if !scope.trusts_program_root(&real)
        && !scope.driver_trusts_program(&real)
        && !driver_repo_script(scope, hook_cwd, &real)
    {
        return false;
    }
    let target = Target {
        base: basename(&lex),
        lex: lex.clone(),
        real: real.clone(),
        hook_cwd,
        scope,
        build_tools_ok: false,
    };
    if target.base.is_empty() {
        return false;
    }
    !line_may_write(text, commands, run_cmd, run, &target)
}

/// The line has a loop or a function, so a command written AFTER the run in
/// the text may execute before a later iteration / call of it. Also read by
/// stage S5c (`s5.rs`, same-line import shadowing).
pub(in crate::detect::ast) fn has_loop_or_function(text: &str) -> bool {
    text.contains("()")
        || text
            .split(|c: char| c.is_whitespace() || ";&|(){}<>".contains(c))
            .any(|t| matches!(t, "for" | "while" | "until" | "select" | "function"))
}

/// Ruling 2026-11-18 T1: the program file `path` run by `commands[run]` is
/// git-tracked AND unmodified: clean in the work tree and index
/// ([`git_tracked_clean`]) and not possibly written by any other part of the
/// same line (redirects of every command, the run's own included; the
/// named-operand writers; any command not known to write only through
/// those). Commands after the run in the text are skipped only when the run
/// is top-level and the line has no loop or function. No injecting variable
/// may be set on the line ([`injects`]). Anything undecidable is `false`.
pub(super) fn tracked_unmodified(
    text: &str,
    commands: &[SimpleCommand],
    run: usize,
    path: &Value,
    scope: &crate::scope::SafeRoots,
) -> bool {
    let Value::Literal(p) = path else {
        return false;
    };
    let Some(run_cmd) = commands.get(run) else {
        return false;
    };
    let Some(hook_cwd) = scope.session_cwd() else {
        return false;
    };
    if sets_injecting_var(commands) {
        return false;
    }
    let harness_core::verdict::Determination::Known(lex) =
        scope.lexical_absolute(p, Some(hook_cwd))
    else {
        return false;
    };
    let Some(real) = scope.resolve(&lex) else {
        return false;
    };
    let target = Target {
        base: basename(&lex),
        lex: lex.clone(),
        real: real.clone(),
        hook_cwd,
        scope,
        build_tools_ok: false,
    };
    if target.base.is_empty() {
        return false;
    }
    if line_may_write(text, commands, run_cmd, run, &target) {
        return false;
    }
    git_tracked_clean(scope, hook_cwd, &real)
}

/// True ONLY when git, asked from the repository that contains the hook's
/// cwd, observes `real` (a canonical path) as a regular file inside that
/// work tree, tracked with a plain `H` index entry (not assume-unchanged /
/// skip-worktree), and with no staged or unstaged change. Every probe is
/// bounded (3 s) and must exit 0; spawn failure, timeout, a non-zero exit, no
/// repository, a path outside it (a symlink leaving the repo included) or
/// unexpected output is `false`.
pub(crate) fn git_tracked_clean(
    scope: &crate::scope::SafeRoots,
    hook_cwd: &str,
    real: &str,
) -> bool {
    use harness_core::verdict::Determination;
    match std::fs::symlink_metadata(real) {
        Ok(m) if m.file_type().is_file() => {}
        Ok(_) | Err(_) => return false,
    }
    let probe = git_probe;
    let Determination::Known(top) = probe(hook_cwd, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    let Some(top) = scope.resolve(top.trim_end_matches('\n')) else {
        return false;
    };
    let Some(rel) = real.strip_prefix(&format!("{}/", top.trim_end_matches('/'))) else {
        return false;
    };
    if rel.is_empty() {
        return false;
    }
    match probe(
        &top,
        &["ls-files", "--error-unmatch", "-v", "-z", "--", rel],
    ) {
        Determination::Known(s) => {
            let recs: Vec<&str> = s.split('\0').filter(|r| !r.is_empty()).collect();
            if recs != [format!("H {rel}").as_str()] {
                return false;
            }
        }
        Determination::Undetermined(_) => return false,
    }
    matches!(
        probe(
            &top,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
                "--",
                rel,
            ],
        ),
        Determination::Known(s) if s.is_empty()
    )
}
