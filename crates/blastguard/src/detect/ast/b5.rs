//! Stage S4 `stdin-program`: the standalone Table B.5 layer (`SUBSET.md`,
//! user rulings 2026-11-18).
//!
//! [`raise`] combines this layer's opinion with the legacy verdict as
//! `max(B.5, legacy)` under `Deny > Ask > Allow`: it never lowers a legacy
//! Deny or Ask. An `Allow` from this layer means "no B.5 objection", never
//! "safe"; it cannot lower anything.
//!
//! # What the layer decides
//!
//! It reads the AST ([`super::analyze`]) of the command. A whole-line
//! `Analysis::Undetermined` (outside the subset, too long, too deep) gives NO
//! opinion (legacy decides, 2026-11-18 (b)), except a line that defines a
//! function anywhere (AST walk, words too) and still cannot be listed: Ask (`b5/fn_def.rs`). For `Known`, every simple command (in `$( )`,
//! pipelines and background jobs) is classified, after unwrapping `env`
//! (also `env -i`, `NAME=V` operands, `env -S STRING` split by `env.rs`; an
//! unsettled STRING → Undetermined), `nohup`, `timeout`, `nice`, `time`,
//! `exec`, `command`, `sudo` and `doas` (backlog e1bb5f7e, user ruling
//! 2026-11-20 Q1: options `-u/-g/-C/-D/-h/-p/-r/-t/-U` skip their argument,
//! `-E -H -n -S -k -A -P` are flags, then `NAME=V` operands; `-s` / `-i`
//! with no command is an implicit shell judged like a bare shell with the
//! wrapper's redirects (ruling Q3); `-l -v -K -V` (and their long names)
//! alone run nothing, with a command word after them → Undetermined; `-e`
//! and any other option → Undetermined. A literal stdin program of a shell
//! reached through `sudo` / `doas` is judged by the full detector as
//! `<shell> -c '<body>'` like every literal shell body; a perl / ruby / node
//! one there is Undetermined (`privileged_literal_body`)):
//!
//! * an interpreter (bash / sh / zsh / dash / ksh / python* / perl / ruby /
//!   node) running a program FILE → Undetermined (rulings 10, 2026-11-18 #2);
//!   the reason names the program file, never a later (data) operand;
//! * perl / ruby / node `-e` (any inline program) → Undetermined;
//! * a LITERAL program body — a `StdinSource::Literal` stdin, or the literal
//!   output of a process substitution (`bash <(echo hi)`, `bash < <(echo
//!   hi)`) or of the previous pipe stage (`printf '%s' x | node`) whose
//!   commands are all `echo` / `printf` literal producers (user ruling
//!   2026-11-18 (a)); a BARE `env CMD` / `command CMD` (no option, no
//!   `NAME=V`) is read as `CMD`, so `env echo "ls" | sh` is the program `ls`
//!   too, but only when the whole top-level line is that one pipeline
//!   ([`bare_wrapper_pipeline`]: no other statement, separator, background
//!   `&`, compound command or substitution, and not inside a body). Any other
//!   line keeps the producer Undetermined. A shell body is analysed by this
//!   layer recursively AND judged by the full detector as `<shell> -c
//!   '<body>'` (`literal_body` / `shell_body`, backlog 68b1a9dc), so its
//!   effects are judged here whatever spelling delivered it (`echo rm -rf
//!   /etc | env bash`, `echo rm\ -rf\ /etc | bash`, `X=/etc; echo rm -rf $X
//!   | bash`), not only when the legacy reading sees a plain `echo WORDS |
//!   bash`. A plain `echo` feeder whose operands' backslashes are each
//!   followed by ASCII punctuation or a space (not `\\`), which every
//!   observed `echo` dialect prints verbatim, or whose stdout is redirected
//!   to itself (`> /dev/stdout`; zsh delivers it twice), is read the same way
//!   but only its Deny is taken (`inert_backslash_echo_program`, 2026-11-21);
//!   otherwise it stays Undetermined as below;
//!   a python / perl / ruby / node body gives no B.5 opinion (python: S5;
//!   perl / ruby / node: the legacy program-text reading judges it). Except
//!   a literal stdin piped in by a compound stage — a brace group of `echo` /
//!   `printf` members, wherever the pipeline sits (`( … )`, `if`, a loop
//!   body) — which the legacy layer may not read: a shell body is judged as
//!   above, python is left to S5, and perl / ruby / node are Undetermined
//!   (`piped_by_compound_stage`, `compound_fed_body`);
//! * any other program from stdin or a process substitution (`bash < x.sh`,
//!   a pipe from a non-literal producer, an fd, `<(cat f)`) → Undetermined,
//!   except a bare shell reading the inherited stdin at the top level, which
//!   gives no opinion (the Bash tool's stdin is empty; user ruling 2026-11-18
//!   (b));
//! * a shell `-c PROG` with a literal PROG: PROG analysed by this layer
//!   recursively (the legacy layer judges its effects); an undetermined PROG
//!   → Undetermined. Inside PROG a command that does not redirect its own
//!   stdin inherits the `-c` shell's stdin (`inherited_stdin`), so a shell
//!   there reading its program from stdin reads THAT (backlog b838630f):
//!   `bash -c 'bash' < x.sh` / `0<` / `<>` (a file whose text is not on the
//!   line), an fd, or a non-literal pipe → Undetermined; a literal (`<<<`,
//!   here-document, `echo … |`) → judged by the full detector as
//!   `<shell> -c '<body>'`;
//! * python: a program file and `-m` → Undetermined (S5 reads inline
//!   programs only); `-c` and a literal stdin program give no B.5 opinion —
//!   stage S5 (`s5.rs`) parses and judges them; any other stdin →
//!   Undetermined;
//! * `eval` with operands → Undetermined, except that the Deny of the code a
//!   lone determined-substitution operand computes is taken
//!   (`determined_eval_program`, backlog d766b5fe);
//! * an undetermined command word (after unwrapping) → Undetermined (Table B
//!   common rules: it may be an interpreter);
//! * direct execution of a path (`./x`, `rel/dir/x`, `target/debug/x`,
//!   `.venv/bin/x`, an absolute path whose directory is not one of
//!   [`SYSTEM_BIN_DIRS`]) → Undetermined (ruling 17); a path in one of
//!   [`SYSTEM_BIN_DIRS`] is classified by its basename like the bare name;
//! * an option of an interpreter or of an unwrapped wrapper that is not
//!   modelled → Undetermined, except an interpreter's lone version / help
//!   flag (`python3 --version`), which runs no program;
//! * everything else (bare names such as `make` / `cargo` / unknown tools,
//!   `source` / `.` — ruling 16, kept legacy) → no opinion.
//!
//! Exceptions to the program-file rows above (user rulings 2026-11-18, T1 /
//! T3):
//!
//! * **T1 — tracked and unmodified.** An interpreter file run or a direct
//!   execution, in the top-level text (not inside a `-c` body), whose
//!   program file git observes as tracked and clean ([`git_tracked_clean`]:
//!   inside the repository of the hook's cwd, plain `H` index entry, no
//!   staged / unstaged change, real path inside the work tree) AND that no
//!   other part of the line may write ([`tracked_unmodified`]) gets no B.5
//!   opinion. perl / ruby / node need the file as their first argument;
//!   `-m` stays Undetermined. Setting `PATH`, `ENV`, `IFS`, `PS4`,
//!   `SHELLOPTS` or a `PYTHON*` / `NODE*` / `PERL*` / `RUBY*` / `BASH*` /
//!   `LD_*` / `DYLD_*` variable anywhere on the line withholds it. Without a
//!   session cwd and resolver (every library consumer) git is never asked
//!   and the file run stays Undetermined.
//! * **`/flow` driver session (user ruling 2026-11-21).** Only when the hook
//!   binary observed the session as a live registered `/flow` driver
//!   ([`crate::flow_driver`], [`crate::scope::SafeRoots::with_driver_programs`]):
//!   an interpreter file run or a direct execution, top-level, whose program
//!   file is a regular file inside the session scratchpad or under the own
//!   worktree's `target/` ([`driver_trusted`]) gets no B.5 opinion, with the
//!   same "no other part of the line may write it" rule as T1; an injecting
//!   variable withholds it except a literal `PATH` of system bin directories
//!   only. Every other undetermined case stays `Ask` here and the driver
//!   session turns it into a `Deny`.
//! * **Plugin cache bins, EVERY session (user ruling 2026-11-30).** A direct
//!   execution of `<canonical HOME>/.claude/plugins/cache/yukineko/<plugin>/
//!   <version>/bin/<file>` (any version, newest or older) gets no B.5 opinion
//!   with no driver registration: the root is a
//!   [`crate::scope::TRUSTED_PROGRAM_ROOTS`] data row consulted through
//!   [`crate::scope::SafeRoots::trusts_program_root`], with the same
//!   no-other-writer / no-injecting-variable rule as the driver row.
//! * **T3 — noexec.** A shell whose options before the operand are only
//!   `-n` clusters (with `x` / `v` / `e` / `u`) gets no B.5 opinion;
//!   `-ni`, `-n -c BODY` (BODY judged as if run) and `x.sh -n` (a script
//!   argument) are read as usual.
//!
//! A program read from a file descriptor (`bash <&'$fd'`) is a Deny (T2 made it
//! Undetermined; superseded by the stdin ruling 2026-12-02), via the stdin row.
//!
//! Undetermined is an `Ask` here; the hook hardens it to Deny for a subagent
//! and every library consumer that calls `Decision::hardened`.
//!
//! # Written-then-run exception (ruling 2026-11-18 #5)
//!
//! When a shell runs a file (`bash x.sh`, `sh x.sh`) or the file is executed
//! directly (`./x.sh`), and an earlier top-level command of the same line
//! writes that file's whole body with a determined text (`cat > x.sh <<'EOF'`,
//! `cat > x.sh <<< lit`, `echo lit > x.sh`, `printf 'lit' > x.sh`; same
//! resolved path), and the writer, the run and everything between them
//! (only `chmod` may sit between) are joined by `&&` only, with the writer
//! itself at the start of a list or reached by `&&` only, the written body is
//! judged as the program by the full detector (`judge`), as
//! `<shell> -c '<body>'` — so a body run by `sh` gets exactly the reading
//! `sh -c` gets (ruling #7). A directly executed body uses its shebang's
//! shell, `sh` without a shebang; a non-shell shebang stays Undetermined.
//! Any other join (`;`, newline, `||`, a pipe), any other intervening
//! command, an append, or a writer this module does not model →
//! Undetermined. A python / perl / ruby / node file written then run stays
//! Undetermined (S5).
//!
//! # Known gaps (not decided here; the legacy layer alone judges them)
//!
//! Wrappers other than the ones unwrapped above (`xargs`, `su`, `flock`,
//! `find -exec`, …) and the programs they run; `BASH_ENV` / `ENV`
//! assignments.

use std::cell::Cell;

use super::{
    analyze, program_source, support::is_echo_option, Analysis, Cause, Context, FdTarget,
    ProgramSource, RedirOp, RedirTarget, SimpleCommand, StdinSource, Value, Word,
};
use crate::detect::VerdictAcc;
use crate::model::Decision;
mod closed_heredoc;
mod determined;
mod driver_repo;
mod fn_def;
use driver_repo::{driver_pytest_trusted, driver_repo_script, git_probe};
mod env;
mod stdin_executor;
mod sudo;
use determined::{
    determined_builtin_eval, determined_dash_c_program, determined_delivered_program,
    determined_eval_program,
};
use env::{env_split_step, env_walk, EnvEnd};

/// Directories whose binaries are judged by basename like the bare command
/// (ruling 2026-11-18 #3). Only the exact directory counts, not a
/// subdirectory of it.
pub(crate) const SYSTEM_BIN_DIRS: &[&str] = &[
    "/bin",
    "/sbin",
    "/usr/bin",
    "/usr/sbin",
    "/usr/libexec",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/opt/local/bin",
    "/opt/local/sbin",
    "/nix/var/nix/profiles/default/bin",
    "/run/current-system/sw/bin",
    "/snap/bin",
];

/// Nesting cap of `-c` / stdin recursion inside this layer and of the
/// full-detector body judgements (written-then-run bodies and literal shell
/// program bodies, [`shell_body`]); deeper → Undetermined.
const MAX_DEPTH: usize = 8;

thread_local! {
    /// How many full-detector body judgements (`judge` calls) are active.
    static JUDGE_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// What the layer needs from its caller.
pub(crate) struct Probes<'a> {
    /// The full detector for a command text (used only for written-then-run
    /// bodies and for literal shell program bodies, [`shell_body`]).
    pub judge: &'a dyn Fn(&str) -> Decision,
    /// The session's location model: the hook's cwd and the path resolver
    /// the tracked-and-unmodified probe ([`git_tracked_clean`]) needs.
    pub scope: &'a crate::scope::SafeRoots,
    /// Whether the caller judges the user's top-level line AND that line is one
    /// bare-wrapper pipeline ([`bare_wrapper_pipeline`]); see
    /// `readings::bare_wrappers_as_written`. Read only at depth 0 (the line
    /// itself, not a `-c` / stdin body). `false` unless the caller computed it.
    pub wrappers_bare: bool,
}

/// Whether `text` is exactly one pipeline and nothing else, judged on its AST
/// (`analyze`): every command is a stage of one pipeline, in order
/// (`Context::Pipeline { pos, len }`), the stages are joined by `|` alone, and
/// the pipeline spans the whole text. A leading or trailing statement, a
/// separator (`;`, `&&`, `||`, newline), a background `&`, a compound command
/// or a substitution puts a command outside the stages, so it is `false`. Also
/// `false` when the text does not evaluate (no answer, so the restrictive
/// reading). Only a top-level line is read through this (see [`Probes`]).
pub(in crate::detect) fn bare_wrapper_pipeline(text: &str) -> bool {
    let Analysis::Known(script) = analyze(text) else {
        return false;
    };
    let stages = &script.commands;
    let Some(first) = stages.first() else {
        return false;
    };
    let Context::Pipeline { len, .. } = first.context else {
        return false;
    };
    if len < 2 || stages.len() != len {
        return false;
    }
    let lead = text.len() - text.trim_start().len();
    if stages[0].span.start != lead {
        return false;
    }
    let mut prev_end = None;
    for (pos, c) in stages.iter().enumerate() {
        if c.context != (Context::Pipeline { pos, len }) {
            return false;
        }
        if let Some(end) = prev_end {
            if text.get(end..c.span.start).map(str::trim) != Some("|") {
                return false;
            }
        }
        prev_end = Some(c.span.end);
    }
    prev_end == Some(lead + text.trim().len())
}

/// `max(B.5, legacy)` (`Deny > Ask > Allow`). A legacy Deny is returned
/// unchanged without consulting this layer; on equal rank the legacy verdict
/// (and its reason) is kept.
pub(crate) fn raise(legacy: Decision, command: &str, judge: &Probes<'_>) -> Decision {
    if legacy.is_deny() {
        return legacy;
    }
    match layer(command, 0, judge, &StdinSource::Inherited) {
        d @ Decision::Deny(_) => d,
        d @ Decision::Ask(_) if matches!(legacy, Decision::Allow) => d,
        _ => legacy,
    }
}

/// True when the pipeline stage feeding `cmd`'s stdin is an `echo` / `printf`
/// (head word read literally). Anything not provably so is `false`, which lands
/// on the stdin-program Deny (restrictive side).
fn fed_by_echo_or_printf(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
) -> bool {
    piped_from(text, commands, idx, cmd)
        // An unquoted glob word is not literal text (`echo * | sh` feeds file names).
        // A `$x` word keeps the exception (pinned by backlog_623b24aa_stdin_literal_probe).
        .filter(|prev| {
            !prev.argv.iter().any(|w| {
                matches!(w.quoting, super::Quoting::Unquoted | super::Quoting::Mixed)
                    && w.raw.contains(['*', '?', '['])
            })
        })
        .and_then(|prev| literals(prev.argv.get(..1)?).ok())
        .is_some_and(|argv| matches!(argv.first().map(|a| &**a), Some("echo" | "printf")))
}

fn undetermined(reason: impl std::fmt::Display) -> Decision {
    super::table_judge::judge_unrecorded(&super::table_judge::facts(
        crate::facts::ast_table::class::B5_UNDETERMINED,
        &reason.to_string(),
        "",
    ))
}

/// This layer's opinion of `text` (`Allow` = no objection).
///
/// `inherited` is what a command of `text` that does not redirect its own
/// stdin reads as stdin: [`StdinSource::Inherited`] (the Bash tool's empty
/// stdin) for the top-level line, and for a `-c PROG` body the stdin of the
/// shell running it (`bash -c 'bash' < x.sh`: the inner `bash` reads
/// `x.sh`), see [`inherited_stdin`].
fn layer(text: &str, depth: usize, judge: &Probes<'_>, inherited: &StdinSource) -> Decision {
    if depth > MAX_DEPTH {
        return undetermined("the program is nested too deeply");
    }
    let script = match fn_def::script(text) {
        Ok(s) => s,
        Err(d) => return d,
    };
    let mut acc = VerdictAcc::default();
    for (i, cmd) in script.commands.iter().enumerate() {
        let v = classify(text, &script.commands, i, cmd, depth, judge, inherited);
        if let Some(deny) = acc.record(v) {
            return deny;
        }
    }
    acc.finish()
}

/// A word's value: `Ok(literal)`, or `Err(reason)` when it is undetermined.
/// Every caller resolves `Err` to its restrictive side (not a modelled
/// option / writer / producer → Undetermined, or an Undetermined verdict).
pub(super) fn literal(w: &Word) -> Result<&str, &str> {
    match &w.value {
        Value::Literal(s) => Ok(s.as_str()),
        Value::Undetermined(r) => Err(r.as_str()),
    }
}

/// Every word of `argv` as a literal; `Err(reason)` of the first one that is
/// undetermined.
fn literals(argv: &[Word]) -> Result<Vec<&str>, &str> {
    argv.iter().map(literal).collect()
}

pub(super) fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// The directory part of a path (`None` without a slash).
pub(super) fn dirname(s: &str) -> Option<&str> {
    let i = s.rfind('/')?;
    Some(if i == 0 {
        "/"
    } else {
        s.get(..i).unwrap_or("")
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    Shell,
    Python,
    PerlLike,
    Node,
}

pub(super) fn family(base: &str) -> Option<Family> {
    match base {
        "bash" | "sh" | "zsh" | "dash" | "ksh" => Some(Family::Shell),
        "perl" | "ruby" => Some(Family::PerlLike),
        "node" | "nodejs" => Some(Family::Node),
        b if b
            .strip_prefix("python")
            .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.')) =>
        {
            Some(Family::Python)
        }
        _ => None,
    }
}

/// A lone flag that only prints a version / help and runs no program.
fn info_only(fam: Family, args: &[Word]) -> bool {
    let [only] = args else { return false };
    let Ok(f) = literal(only) else { return false };
    match fam {
        Family::Shell => matches!(f, "--version" | "--help"),
        Family::Python => matches!(f, "--version" | "-V" | "-VV" | "--help" | "-h"),
        Family::PerlLike => matches!(f, "-v" | "-V" | "--version" | "-h" | "--help"),
        Family::Node => matches!(f, "-v" | "--version" | "-h" | "--help"),
    }
}

/// Where unwrapping a wrapper leaves the command.
pub(super) enum Unwrapped {
    /// The wrapped command starts at this argv index.
    At(usize),
    /// Nothing is run (`env` alone, `command -v x`).
    Nothing,
    /// A wrapper option not modelled.
    Undetermined(String),
    /// The wrapper runs a shell of its own with no command (`sudo -s`,
    /// `sudo -i`, `doas -s`): judged like a bare shell with the wrapper's
    /// redirects ([`implicit_shell`]); in `classify` a literal stdin body of
    /// it is also judged by the full detector (`privileged_literal_body`).
    ImplicitShell,
    /// `argv[k]` is not an unwrapped wrapper.
    NotWrapper,
}

/// `argv[k]` as an unwrapped wrapper (see the module doc for the set).
pub(super) fn unwrap_at(argv: &[Word], k: usize) -> Unwrapped {
    unwrap_at_shell(argv, k, &mut false)
}

/// [`unwrap_at`], also setting `*shell_cmd` when the result is `At(i)` of a
/// sudo / doas in shell mode (`-s`, `-i`, `--shell`, `--login`) whose command
/// words `argv[i..]` the wrapper's shell runs as ONE `-c` body (backlog
/// 8f8acf5e). The returned `Unwrapped` is the same as `unwrap_at`'s.
fn unwrap_at_shell(argv: &[Word], k: usize, shell_cmd: &mut bool) -> Unwrapped {
    let Some(Ok(name)) = argv.get(k).map(literal) else {
        return Unwrapped::NotWrapper;
    };
    let base = basename(name);
    let word = |i: usize| argv.get(i).map(literal);
    let mut i = k + 1;
    let undet = |o: &str| Unwrapped::Undetermined(format!("`{base}` option `{o}` is not modelled"));
    match base {
        // `-S` is modelled only by `classify` (`env_split_at`).
        "env" => match env_walk(argv, k) {
            EnvEnd::Unwrapped(u) => u,
            EnvEnd::Split { flag, .. } => undet(flag),
        },
        "nohup" => match word(i) {
            Some(Ok("--")) => Unwrapped::At(i + 1),
            Some(Ok(w)) if w.starts_with('-') => undet(w),
            _ => Unwrapped::At(i),
        },
        "timeout" => {
            loop {
                match word(i) {
                    Some(Ok("--")) => {
                        i += 1;
                        break;
                    }
                    Some(Ok(
                        "--foreground" | "--preserve-status" | "-v" | "--verbose" | "-f" | "-p",
                    )) => i += 1,
                    Some(Ok("-s" | "-k" | "--signal" | "--kill-after")) => i += 2,
                    Some(Ok(w))
                        if w.starts_with("--signal=")
                            || w.starts_with("--kill-after=")
                            || ((w.starts_with("-s") || w.starts_with("-k")) && w.len() > 2) =>
                    {
                        i += 1
                    }
                    Some(Ok(w)) if w.starts_with('-') => return undet(w),
                    Some(Err(_)) => {
                        return Unwrapped::Undetermined(
                            "a `timeout` operand is undetermined".into(),
                        )
                    }
                    _ => break,
                }
            }
            // DURATION, then the command.
            Unwrapped::At(i + 1)
        }
        "nice" => loop {
            match word(i) {
                Some(Ok("-n" | "--adjustment")) => i += 2,
                Some(Ok("--")) => return Unwrapped::At(i + 1),
                Some(Ok(w))
                    if w.starts_with("--adjustment=")
                        || (w.starts_with("-n") && w.len() > 2)
                        || (w.len() > 1
                            && w.starts_with('-')
                            && w[1..].chars().all(|c| c.is_ascii_digit())) =>
                {
                    i += 1
                }
                Some(Ok(w)) if w.starts_with('-') => return undet(w),
                _ => return Unwrapped::At(i),
            }
        },
        "time" => match word(i) {
            Some(Ok("-p")) => Unwrapped::At(i + 1),
            Some(Ok(w)) if w.starts_with('-') => undet(w),
            _ => Unwrapped::At(i),
        },
        "exec" => loop {
            match word(i) {
                Some(Ok("-a")) => i += 2,
                Some(Ok("-c" | "-l" | "-cl" | "-lc")) => i += 1,
                Some(Ok("--")) => return Unwrapped::At(i + 1),
                Some(Ok(w)) if w.starts_with('-') => return undet(w),
                _ => return Unwrapped::At(i),
            }
        },
        "command" => loop {
            match word(i) {
                Some(Ok("-p")) => i += 1,
                Some(Ok("-v" | "-V")) => return Unwrapped::Nothing,
                Some(Ok("--")) => return Unwrapped::At(i + 1),
                Some(Ok(w)) if w.starts_with('-') => return undet(w),
                _ => return Unwrapped::At(i),
            }
        },
        // SUBSET.md Table B.3 `sudo`, `doas` row (user ruling 2026-11-20 Q1, Q3).
        // sudo(8) long options are modelled by `sudo_long` (sudo only).
        "sudo" | "doas" => sudo::unwrap_sudo(argv, base, i, shell_cmd),
        _ => Unwrapped::NotWrapper,
    }
}

/// `cmd` as the bare shell an [`Unwrapped::ImplicitShell`] wrapper runs: the
/// argv is `sh` alone, the redirects (its stdin) stay the wrapper's.
pub(super) fn implicit_shell(cmd: &SimpleCommand) -> SimpleCommand {
    let span = cmd.argv.first().map_or(0..0, |w| w.span.clone());
    SimpleCommand {
        argv: vec![Word {
            raw: "sh".into(),
            value: Value::Literal("sh".into()),
            quoting: super::Quoting::Unquoted,
            span,
        }],
        ..cmd.clone()
    }
}

/// The B.5 opinion of one simple command (`commands[idx]`). A sudo / doas in
/// shell mode followed by a command word (`sudo -s 'rm -rf /etc'`, backlog
/// 8f8acf5e, user ruling 2026-11-21) takes the stricter of the direct-argv
/// reading ([`classify_walk`]), a floor of Ask, and the verdict of the words
/// judged as a shell body ([`sudo::wrapper_shell_command`]).
fn classify(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
    depth: usize,
    judge: &Probes<'_>,
    inherited: &StdinSource,
) -> Decision {
    let mut wrapper_body: Option<Decision> = None;
    let direct = classify_walk(
        text,
        commands,
        idx,
        cmd,
        depth,
        judge,
        inherited,
        &mut wrapper_body,
    );
    let Some(body) = wrapper_body else {
        return direct;
    };
    let mut acc = VerdictAcc::default();
    for d in [
        undetermined("a wrapper's shell runs the command words as one shell body"),
        direct,
        body,
    ] {
        if let Some(deny) = acc.record(d) {
            return deny;
        }
    }
    acc.finish()
}

/// The direct-argv reading of [`classify`]; `wrapper_body` receives the
/// shell-body verdict of a shell-mode sudo / doas command.
#[allow(clippy::too_many_arguments)]
fn classify_walk(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
    depth: usize,
    judge: &Probes<'_>,
    inherited: &StdinSource,
    wrapper_body: &mut Option<Decision>,
) -> Decision {
    let mut k = 0;
    // Reached through `sudo` / `doas` (see `privileged_literal_body`).
    let mut privileged = false;
    let mut implicit: Option<SimpleCommand> = None;
    let mut split_cmd: Option<SimpleCommand> = None;
    let mut splits = 0;
    let mut cmd = cmd;
    loop {
        // `env -S STRING`: the split words replace it (see `env_split_at`).
        if let Some(step) = env_split_step(cmd, k, &mut splits) {
            match step {
                Ok(next) => {
                    cmd = split_cmd.insert(next);
                    continue;
                }
                Err(r) => return undetermined(r),
            }
        }
        let mut shell_cmd = false;
        match unwrap_at_shell(&cmd.argv, k, &mut shell_cmd) {
            Unwrapped::NotWrapper => break,
            Unwrapped::Nothing => return Decision::Allow,
            Unwrapped::Undetermined(r) => return undetermined(r),
            Unwrapped::ImplicitShell => {
                privileged = true;
                cmd = implicit.insert(implicit_shell(cmd));
                k = 0;
                break;
            }
            Unwrapped::At(next) => {
                if shell_cmd && wrapper_body.is_none() {
                    *wrapper_body = Some(sudo::wrapper_shell_command(
                        cmd, next, depth, judge, inherited,
                    ));
                }
                privileged |= cmd
                    .argv
                    .get(k)
                    .and_then(|w| literal(w).ok())
                    .is_some_and(|n| matches!(basename(n), "sudo" | "doas"));
                k = next;
            }
        }
    }
    let Some(first) = cmd.argv.get(k) else {
        return Decision::Allow;
    };
    // An undetermined command word may be an interpreter: Undetermined.
    let name = match literal(first) {
        Ok(name) => name,
        Err(r) => {
            return undetermined(format_args!(
                "the command word is undetermined ({r}) and may run a program"
            ))
        }
    };
    let sys_dir = |d: &str| SYSTEM_BIN_DIRS.contains(&d);
    if name.contains('/') && !dirname(name).is_some_and(sys_dir) {
        let target = super::eval::resolve_at(&cmd.cwd, Value::Literal(name.to_string()));
        if let Some(d) = written_then_run(text, commands, idx, &target, Runner::Direct, judge) {
            return d;
        }
        if basename(name) != "node" || super::node_named::line_unsafe_for_node(commands, idx) {
            if depth == 0 && tracked_unmodified(text, commands, idx, &target, judge.scope) {
                return Decision::Allow;
            }
            // Ruling 2026-11-21: a live `/flow` driver's own scratchpad script
            // / own-worktree `target/` binary gets no B.5 opinion.
            if depth == 0 && driver_trusted(text, commands, idx, &target, judge.scope) {
                return Decision::Allow;
            }
            return undetermined(format_args!(
                "direct execution of the program file `{name}`, whose text is not in the command"
            ));
        }
    }
    let base = basename(name);
    let args = cmd.argv.get(k + 1..).unwrap_or(&[]);
    let Some(fam) = family(base) else {
        return stdin_executor::judge_head(text, commands, idx, cmd, base, args, depth, judge);
    };
    // Ruling 2026-12-05: `node` is Allow unless the line may plant it / move PATH.
    let node_ok = fam == Family::Node && !super::node_named::line_unsafe_for_node(commands, idx);
    if info_only(fam, args) || node_ok {
        return Decision::Allow;
    }
    // Ruling 2026-11-18 T3: a noexec syntax check runs no program.
    if fam == Family::Shell && noexec_only(args) {
        return Decision::Allow;
    }
    // A shell given `-c` and nothing else runs no program: it fails with
    // "-c: option requires an argument", exit 2, even with a piped stdin
    // (observed 2026-11-19, relay bgr-41bb2e87c9a7). No B.5 opinion (the
    // legacy verdict stands). Only this exact shape is covered; any other
    // `-c` spelling without an operand, and zsh / dash / ksh (not observed),
    // stay Undetermined.
    if matches!(base, "bash" | "sh") && dash_c_alone(args) {
        return Decision::Allow;
    }
    let inner = SimpleCommand {
        argv: cmd.argv.get(k..).unwrap_or(&[]).to_vec(),
        ..cmd.clone()
    };
    let Some(source) = program_source(&inner) else {
        return Decision::Allow;
    };
    // A program delivered as literal text by a process substitution or a
    // pipe (user ruling 2026-11-18 (a)) is read like a literal stdin body.
    // A bare wrapper reads as its producer only when the top-level line and
    // the top-level line is one bare-wrapper pipeline (`Probes::wrappers_bare`,
    // set by the caller from `readings::bare_wrappers_as_written`), and this is
    // that line, not a body (depth 0).
    let wrappers_ok = judge.wrappers_bare && depth == 0;
    if let Some(body) = literal_delivered_program(text, commands, idx, cmd, &source, k, wrappers_ok)
    {
        return literal_body(fam, base, &body, depth, judge);
    }
    // A program a determined producer PIPELINE delivers (`bash <(echo hi |
    // cat)`, `seq 10 | sort | bash`, `bash <(echo "$(echo hi)")`, backlog
    // 40dc52c0) is read the same way; see `determined_delivered_program`.
    if let Some(body) = determined_delivered_program(text, commands, idx, cmd, &source, k) {
        return literal_body(fam, base, &body, depth, judge);
    }
    // A plain `echo` feeder whose backslashes no dialect decodes or whose
    // stdout goes to `/dev/stdout` (backlog 68b1a9dc): only its Deny is
    // taken; anything else falls through to the readings below unchanged.
    if fam == Family::Shell && matches!(source, ProgramSource::Stdin(StdinSource::FromCommand)) {
        if let Some(body) = inert_backslash_echo_program(text, commands, idx, cmd) {
            if let d @ Decision::Deny(_) = shell_body(base, &body, depth, judge) {
                return d;
            }
        }
    }
    // A `-c` operand that is a determined word built from `$( )`
    // substitutions (`bash -c "$(echo 'rm -rf /etc')"`, backlog 28019c35):
    // see `determined_dash_c_program`. Raise-only: only its Deny is taken.
    if let Some(deny) = determined_dash_c_program(text, fam, base, args, &source, judge) {
        return deny;
    }
    match (fam, source) {
        (fam, ProgramSource::Undetermined(r)) => {
            // User ruling 2026-11-28 (backlog b6726716): driver session,
            // `python -m pytest` on clean tracked repo `scripts/` files.
            if depth == 0
                && fam == Family::Python
                // Also driver ruling 2026-12-05 (provisional): `python -m
                // venv D` directly followed by sourcing `D/bin/activate`.
                && (driver_pytest_trusted(commands, idx, args, judge.scope)
                    || super::rustup::venv_then_activate(commands, idx, args))
            {
                return Decision::Allow;
            }
            undetermined(format_args!("`{base}`: {r}"))
        }
        (Family::Shell, ProgramSource::InlineLiteral(prog)) => {
            layer(&prog, depth + 1, judge, inherited_stdin(cmd, inherited))
        }
        (fam, ProgramSource::Stdin(StdinSource::Literal(body))) => {
            if piped_by_compound_stage(text, commands, idx, cmd) {
                return compound_fed_body(fam, base, &body, depth, judge);
            }
            if privileged {
                return privileged_literal_body(fam, base, &body, depth, judge);
            }
            literal_body(fam, base, &body, depth, judge)
        }
        // A shell reading the stdin it inherits reads `inherited`. At the top
        // level that is the Bash tool's stdin, which is empty: no B.5 opinion
        // (user ruling 2026-11-18 (b)). Inside a `-c PROG` body it is the
        // stdin of the enclosing shell (backlog b838630f: `bash -c 'bash' <
        // x.sh` runs `x.sh`), judged as if this shell read it directly.
        (Family::Shell, ProgramSource::Stdin(StdinSource::Inherited)) => match inherited {
            StdinSource::Inherited => Decision::Allow,
            StdinSource::Literal(body) => compound_fed_body(fam, base, body, depth, judge),
            src => undetermined(format_args!(
                "`{base}` reads its program from the stdin of the enclosing `-c` shell, {}",
                stdin_phrase(src)
            )),
        },
        (Family::Python, ProgramSource::InlineLiteral(_)) => Decision::Allow,
        // Backlog 1f968657: an in-place `-i` perl / ruby edit of FILE with an
        // inline program. Its write target is judged by the legacy layer
        // (`system_paths::perl_in_place_files`) and its program text by the
        // legacy program-text reading, exactly as for a literal stdin body
        // ([`literal_body`]): no B.5 opinion. Without `-i` an inline program
        // stays Undetermined.
        (Family::PerlLike, ProgramSource::InlineLiteral(_)) if perl_in_place_flag(args) => {
            Decision::Allow
        }
        (_, ProgramSource::InlineLiteral(_)) => {
            undetermined(format_args!("`{base}` runs an inline program"))
        }
        // User ruling 2026-12-02 (backlog aa561e6d): a program fed on stdin from
        // another command (`cat x.sh | sh`) or from a redirected file
        // (`sh < x.sh`) or a file descriptor (`sh <&3`) is a Deny. Every other
        // stdin source (an inherited stdin inside `-c`, an undetermined one)
        // stays Undetermined.
        // A script NAMED as an argument is `ProgramSource::File`, below.
        // An `echo` / `printf` feeder carries literal text on the command line, which
        // the ruling leaves to the literal reading, so an unreadable one keeps its
        // Undetermined (the arm below).
        (
            _,
            ProgramSource::Stdin(
                src @ (StdinSource::FromCommand | StdinSource::File(_) | StdinSource::Fd(_)),
            ),
        ) if !(matches!(src, StdinSource::FromCommand)
            && fed_by_echo_or_printf(text, commands, idx, cmd)) =>
        {
            // The ruling's wording is the interpreter rule's (C7); this site only
            // observes which program is fed and how.
            crate::detect::interpreter::judge_stdin_program_denied(format!(
                "`{base}` reads its program from {} — blastguard cannot judge what it would \
do (Table B.5)",
                stdin_phrase(&src)
            ))
        }
        (_, ProgramSource::Stdin(src)) => undetermined(format_args!(
            "`{base}` reads its program from {}",
            stdin_phrase(&src)
        )),
        (fam, ProgramSource::File(path)) => {
            if fam == Family::Shell {
                if let Some(d) =
                    written_then_run(text, commands, idx, &path, Runner::Shell(base), judge)
                {
                    return d;
                }
            }
            // Ruling 2026-11-18 T1 (interpreter file runs; `-m` never gets
            // here: its source is `Undetermined`).
            if depth == 0
                && file_operand_first(fam, args)
                && tracked_unmodified(text, commands, idx, &path, judge.scope)
            {
                return Decision::Allow;
            }
            // User ruling 2026-11-21 (live `/flow` driver session).
            if depth == 0
                && file_operand_first(fam, args)
                && driver_trusted(text, commands, idx, &path, judge.scope)
            {
                return Decision::Allow;
            }
            let shown = match &path {
                Value::Literal(p) => format!("`{p}`"),
                Value::Undetermined(r) => format!("whose path is undetermined ({r})"),
            };
            undetermined(format_args!(
                "`{base}` runs the program file {shown}, whose text is not in the command"
            ))
        }
    }
}

/// Whether a perl / ruby argument list carries the in-place switch `-i[ext]`
/// before its `-e` program. Only literal option clusters are read; the scan
/// stops at the first operand and at the `-e` cluster's program. `-i`
/// swallows the rest of its cluster as the backup extension, so nothing after
/// it is read as a switch (perl: `-pie` is extension `e`). Anything not
/// literal answers `false` (the restrictive side: stays Undetermined).
fn perl_in_place_flag(args: &[Word]) -> bool {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let Ok(v) = literal(a) else { return false };
        let Some(flags) = v
            .strip_prefix('-')
            .filter(|f| !f.is_empty() && !f.starts_with('-'))
        else {
            return false;
        };
        let mut chars = flags.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                'i' => return true,
                'e' | 'E' => {
                    if chars.peek().is_none() {
                        it.next();
                    }
                    break;
                }
                _ => {}
            }
        }
    }
    false
}

/// What a command inside the `-c PROG` body of `cmd` reads as stdin when it
/// does not redirect its own: `cmd`'s stdin (a redirect, a pipe, a
/// here-document), or — when `cmd` itself inherits — what `cmd` inherits
/// (`inherited`), so the outer redirect reaches through nested `-c` bodies
/// (`bash -c 'bash -c "bash"' < x.sh`). A redirect inside PROG replaces it as
/// usual (the evaluator applies PROG's own redirects to `cmd.stdin` of the
/// inner commands).
fn inherited_stdin<'a>(cmd: &'a SimpleCommand, inherited: &'a StdinSource) -> &'a StdinSource {
    match cmd.stdin {
        StdinSource::Inherited => inherited,
        ref own => own,
    }
}

/// A literal program body (a `StdinSource::Literal` stdin, or the text
/// [`literal_delivered_program`] / [`determined_delivered_program`] read): a
/// shell body is judged by [`shell_body`] — this layer's recursive reading
/// AND the full detector as `<shell> -c '<body>'`, raise-only — so its
/// EFFECTS (`rm -rf /etc`) are judged here, not left to the legacy layer
/// (backlog 68b1a9dc: the legacy reading sees only a plain `echo WORDS |
/// bash`, so `echo rm -rf /etc | env bash`, `echo rm\ -rf\ /etc | bash`,
/// `X=/etc; echo rm -rf $X | bash` were only Ask). Any other interpreter's
/// body gives no B.5 opinion (python: stage S5, `s5.rs`, judges it; perl /
/// ruby / node: the legacy program-text reading decides, user ruling
/// 2026-11-18 (a)).
///
/// The body is read with [`StdinSource::Inherited`] as its `inherited`
/// stdin, as at the top level. Its commands really inherit the unread
/// remainder of that same literal (`printf 'bash\necho x' | bash`: the inner
/// `bash` reads `echo x`); this layer does not split the literal, but every
/// line of it is already a command of `body` and is judged as one here.
fn literal_body(fam: Family, base: &str, body: &str, depth: usize, judge: &Probes<'_>) -> Decision {
    match fam {
        Family::Shell => shell_body(base, body, depth, judge),
        Family::Python | Family::PerlLike | Family::Node => Decision::Allow,
    }
}

/// A literal shell program body run by `base`: this layer's recursive
/// reading of it, then (unless that already denies) the full detector's
/// verdict on `<base> -c '<body>'` ([`judge_body`], bounded by
/// [`MAX_DEPTH`] nested judgements). The worse of the two (`Deny > Ask >
/// Allow`) is returned; the caller combines it raise-only ([`raise`]).
fn shell_body(base: &str, body: &str, depth: usize, judge: &Probes<'_>) -> Decision {
    let mut acc = VerdictAcc::default();
    if let Some(deny) = acc.record(layer(body, depth + 1, judge, &StdinSource::Inherited)) {
        return deny;
    }
    if let Some(deny) = acc.record(judge_body(body, Runner::Shell(base), judge)) {
        return deny;
    }
    acc.finish()
}

/// Whether the literal stdin of `commands[idx]` (`cmd`) was piped in by a
/// stage that is NOT one simple producer written right before the `|` — in
/// practice a brace group `{ echo a; printf b; } |` whose members' outputs
/// the evaluator concatenated (`support::brace_group_stdin`).
///
/// Why it matters (backlog 7eb86bb3 follow-up, finding 1 of
/// `tests/brace_group_feeder_adversarial_20261120.rs`): the legacy layer
/// recognises a brace-group feeder only in the shapes
/// `payload/brace_feeder.rs` models — not inside `( … )`, `if` or a loop
/// body — and there it read the last member alone (`( { printf 'rm -rf /e';
/// printf 'tc'; } | bash )` was Allow). A SHELL body is judged by the full
/// detector in either case ([`literal_body`] and [`compound_fed_body`] both
/// use [`shell_body`], backlog 68b1a9dc), so for a shell this only matters
/// historically; what still differs is a perl / ruby / node body, which is
/// Undetermined here ([`compound_fed_body`]) but gives no B.5 opinion from a
/// plain producer ([`literal_body`]). Over-matching is restrictive only.
///
/// `false` when `cmd` has a stdin redirection of its own (that redirection,
/// not the pipe, delivered the literal) or is not a later pipeline stage.
/// Anything that cannot be placed as the plain shape is `true` (the
/// restrictive side): the command before `cmd` missing, in another stage,
/// or separated from it by anything but `|`.
fn piped_by_compound_stage(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
) -> bool {
    if cmd.redirects.iter().any(stdin_redirect) {
        return false;
    }
    let Context::Pipeline { pos, len } = cmd.context else {
        return false;
    };
    if pos == 0 {
        return false;
    }
    let Some(prev) = idx.checked_sub(1).and_then(|j| commands.get(j)) else {
        return true;
    };
    if prev.context != (Context::Pipeline { pos: pos - 1, len }) {
        return true;
    }
    text.get(prev.span.end..cmd.span.start).map(str::trim) != Some("|")
}

/// A literal program piped in by a compound stage
/// ([`piped_by_compound_stage`]): a shell body is judged by [`shell_body`]
/// (this layer's reading and the full detector as `<shell> -c '<body>'`), as
/// in [`literal_body`], so its effects are judged wherever the pipeline sits. A python body
/// is read by stage S5 from the same AST literal (no B.5 opinion, as in
/// [`literal_body`]). A perl / ruby / node body is Undetermined: this layer
/// does not read those programs and the legacy reading may not see this text.
fn compound_fed_body(
    fam: Family,
    base: &str,
    body: &str,
    depth: usize,
    judge: &Probes<'_>,
) -> Decision {
    match fam {
        Family::Shell => shell_body(base, body, depth, judge),
        Family::Python => Decision::Allow,
        Family::PerlLike | Family::Node => undetermined(format_args!(
            "`{base}` reads its program from a compound pipeline stage (a brace group's \
             output), which this layer does not read for `{base}`"
        )),
    }
}

/// A literal stdin program (here-string, here-document) of an interpreter
/// reached through `sudo` / `doas`, including their implicit shell (`sudo -i
/// <<< 'rm -rf /etc'`, backlog e1bb5f7e adversarial finding: the legacy
/// layer reads `bash <<< X` but not the same body behind the wrapper, and
/// `sudo -i <<< 'rm -rf /etc'` was Allow). A shell body is judged by
/// [`shell_body`] — the full detector as `<shell> -c '<body>'`, exactly like
/// the unwrapped shell's `-c` — as every literal shell body is. Python is
/// left to S5 (which unwraps the same wrappers through [`unwrap_at`]);
/// perl / ruby / node are Undetermined.
fn privileged_literal_body(
    fam: Family,
    base: &str,
    body: &str,
    depth: usize,
    judge: &Probes<'_>,
) -> Decision {
    match fam {
        Family::Shell | Family::Python => compound_fed_body(fam, base, body, depth, judge),
        Family::PerlLike | Family::Node => undetermined(format_args!(
            "`{base}` behind `sudo` / `doas` reads a literal program this layer does not read \
             for `{base}`"
        )),
    }
}

/// The text a simple command prints when it is a literal producer: `echo`
/// with literal operands (no option, no backslash), `printf` with a literal
/// format without `%` (`\n` the only escape), or `printf '%s' X` /
/// `printf '%s\n' X` with a backslash-free `X`. A BARE `env` or `command`
/// in front of one of those (see [`bare_wrapped_command`]) produces the same
/// text when `wrappers_ok` (the top-level line is one bare-wrapper pipeline,
/// see [`bare_wrapper_pipeline`]): `env echo "ls"` and
/// `command printf "ls"` print what `echo "ls"` and `printf "ls"` print.
/// `None` for anything else, or with a redirect or an assignment.
fn producer_output(c: &SimpleCommand, wrappers_ok: bool) -> Option<String> {
    if !c.redirects.is_empty() || !c.assignments.is_empty() {
        return None;
    }
    let Ok(argv) = literals(&c.argv) else {
        return None; // not a literal producer: the caller stays Undetermined
    };
    producer_argv_output(bare_wrapped_command(&argv, wrappers_ok)?)
}

/// The command a bare exec wrapper runs, read from the parsed argv words.
/// `env CMD …` is bare when the word after `env` is neither an option (`-i`,
/// `-S`, `--`, …) nor a `NAME=V` operand; `command CMD …` is bare when the
/// word after `command` is not an option (`-p`, `-v`, `-V`). For any other
/// argv the argv itself is returned. `None` when a wrapper has no word after
/// it or is not bare, so the caller stays Undetermined, and always when
/// `allowed` is false (the top-level line is not one bare-wrapper pipeline,
/// see [`bare_wrapper_pipeline`]). A wrapper is not unwrapped twice:
/// `env command echo` is not a producer.
fn bare_wrapped_command<'a, 'b>(argv: &'b [&'a str], allowed: bool) -> Option<&'b [&'a str]> {
    match argv.split_first() {
        Some((&("env" | "command"), rest)) => {
            let first = rest.first()?;
            (allowed && !first.starts_with('-') && !first.contains('=')).then_some(rest)
        }
        _ => Some(argv),
    }
}

/// [`producer_output`] of an argv whose wrappers (if any) are already removed.
fn producer_argv_output(argv: &[&str]) -> Option<String> {
    let only_newline_escapes = |f: &str| !f.replace("\\n", "").contains('\\');
    match argv {
        ["echo", rest @ ..] => {
            if rest.first().is_some_and(|a| is_echo_option(a))
                || rest.iter().any(|a| a.contains('\\'))
            {
                return None;
            }
            Some(format!("{}\n", rest.join(" ")))
        }
        ["printf", "%s", x] if !x.contains('\\') => Some((*x).to_string()),
        ["printf", "%s\\n", x] if !x.contains('\\') => Some(format!("{x}\n")),
        ["printf", fmt] if !fmt.contains('%') && only_newline_escapes(fmt) => {
            Some(fmt.replace("\\n", "\n"))
        }
        _ => None,
    }
}

/// Whether a backslash in an `echo` operand is followed only by characters
/// no `echo` dialect decodes: every `\` is followed by ASCII punctuation or a
/// space, other than a second `\`. Letters and digits (`\a \b \c \e \E \f \n
/// \r \t \v \x \u \U \0NNN`) and `\\` are excluded, as is a trailing `\`.
///
/// Observed by the run coordinator on macOS, 2026-11-21: `/bin/bash`,
/// `/bin/sh`, `/bin/zsh`, `/bin/dash`, `/bin/ksh` and `/bin/bash -O
/// xpg_echo`, each given `-c "echo 'a\\ b \\; c\\-d\\/e\\.f'"`, ALL printed
/// `a\ b \; c\-d\/e\.f` (the backslash kept verbatim); the control `/bin/zsh
/// -c "echo 'a\\n\\tb'"` printed `a`, a newline, a TAB, `b` (zsh decodes
/// `\n` / `\t`), so decoding dialects exist and the probe saw them.
fn inert_backslashes(operand: &str) -> bool {
    let mut it = operand.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some(n) if n == ' ' || (n.is_ascii_punctuation() && n != '\\') => {}
                _ => return false,
            }
        }
    }
    true
}

/// A redirection of stdin (fd 0): `<`, `<>`, `<&`, a here-document or a
/// here-string.
fn stdin_redirect(r: &super::Redirect) -> bool {
    matches!(r.fd, None | Some(0))
        && matches!(
            r.op,
            RedirOp::In | RedirOp::InOut | RedirOp::DupIn | RedirOp::HereDoc | RedirOp::HereString
        )
}

/// The stage right before `cmd` (`commands[idx]`) in its pipeline, joined
/// to it by `|` alone; `None` when it cannot be placed so.
fn piped_from<'a>(
    text: &str,
    commands: &'a [SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
) -> Option<&'a SimpleCommand> {
    let Context::Pipeline { pos, len } = cmd.context else {
        return None;
    };
    let prev = commands.get(idx.checked_sub(1)?)?;
    if pos == 0 || prev.context != (Context::Pipeline { pos: pos - 1, len }) {
        return None;
    }
    (text.get(prev.span.end..cmd.span.start)?.trim() == "|").then_some(prev)
}

/// The program a shell `cmd` (`commands[idx]`, no stdin redirect of its own)
/// reads from the previous pipe stage when that is a plain `echo` (no
/// wrapper or assignment; a leading-dash first operand is refused, as
/// before) whose literal operands' backslashes are each [`inert_backslashes`]
/// and which either holds one or redirects stdout only to itself
/// (`support::stdout_to_itself`: `> /dev/stdout`, `>> /dev/fd/1`; zsh MULTIOS
/// then delivers the output twice, bash once — the body's effects run first
/// in both): the operands joined by spaces, backslashes kept.
/// [`producer_argv_output`] refuses both; the caller takes only a Deny from
/// this reading (backlog 68b1a9dc: `echo 'echo rm\ -rf\ /etc | bash' |
/// bash`, `echo rm -rf /etc > /dev/stdout | bash`).
fn inert_backslash_echo_program(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
) -> Option<String> {
    if cmd.redirects.iter().any(stdin_redirect) {
        return None;
    }
    let prev = piped_from(text, commands, idx, cmd)?;
    if !prev.redirects.iter().all(super::support::stdout_to_itself) || !prev.assignments.is_empty()
    {
        return None;
    }
    let argv = literals(&prev.argv).ok()?;
    let ["echo", rest @ ..] = argv.as_slice() else {
        return None;
    };
    if rest.first().is_some_and(|a| is_echo_option(a))
        || (prev.redirects.is_empty() && !rest.iter().any(|a| a.contains('\\')))
        || !rest.iter().all(|a| inert_backslashes(a))
    {
        return None;
    }
    Some(format!("{}\n", rest.join(" ")))
}

/// The literal output of the process substitution whose `<( … )` spans
/// `range`: every command inside it is a [`producer_output`] of the
/// substitution's own list, joined by `;`, `&&` or newlines only.
fn procsub_content(
    text: &str,
    commands: &[SimpleCommand],
    range: &std::ops::Range<usize>,
    wrappers_ok: bool,
) -> Option<String> {
    let open = range.start.checked_add(2)?;
    let close = range.end.checked_sub(1)?;
    if text.get(range.start..open)? != "<(" || text.get(close..range.end)? != ")" {
        return None;
    }
    let inside: Vec<&SimpleCommand> = commands
        .iter()
        .filter(|c| c.span.start >= open && c.span.end <= close)
        .collect();
    if inside.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut pos = open;
    for c in &inside {
        if c.context != Context::ProcessSubstitution || c.span.start < pos {
            return None;
        }
        let g = text.get(pos..c.span.start)?;
        let sep_ok = g
            .chars()
            .all(|ch| ch.is_whitespace() || ch == ';' || ch == '&')
            && (!g.contains('&') || g.trim() == "&&");
        if !sep_ok {
            return None;
        }
        out.push_str(&producer_output(c, wrappers_ok)?);
        pos = c.span.end;
    }
    let tail = text.get(pos..close)?;
    tail.chars()
        .all(|ch| ch.is_whitespace() || ch == ';')
        .then_some(out)
}

/// The program `cmd` (argv from `k`) reads, when it is delivered as literal
/// text by a process substitution (`bash <(echo hi)`, `bash < <(echo hi)`)
/// or by the previous stage of a pipe (`printf '%s' x | node`).
pub(super) fn literal_delivered_program(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
    source: &ProgramSource,
    k: usize,
    wrappers_ok: bool,
) -> Option<String> {
    match source {
        // `bash <(…)`: the first non-option operand is the substitution.
        ProgramSource::Undetermined(_) | ProgramSource::File(Value::Undetermined(_)) => {
            let w = cmd
                .argv
                .get(k + 1..)?
                .iter()
                .find(|w| !literal(w).is_ok_and(|s| s.starts_with('-')))?;
            if !w.raw.starts_with("<(") {
                return None;
            }
            procsub_content(text, commands, &w.span, wrappers_ok)
        }
        ProgramSource::Stdin(StdinSource::Literal(_)) => None,
        ProgramSource::Stdin(_) => {
            let ins: Vec<_> = cmd.redirects.iter().filter(|r| stdin_redirect(r)).collect();
            if let [r] = ins.as_slice() {
                // `< <(…)` as the only stdin redirect.
                if r.op != RedirOp::In || r.target != RedirTarget::ProcessSubstitution {
                    return None;
                }
                let at = text.get(r.span.clone())?.find("<(")?;
                return procsub_content(
                    text,
                    commands,
                    &(r.span.start + at..r.span.end),
                    wrappers_ok,
                );
            }
            if !ins.is_empty() {
                return None;
            }
            // `producer | cmd`: the previous stage is one literal producer.
            producer_output(piped_from(text, commands, idx, cmd)?, wrappers_ok)
        }
        _ => None,
    }
}

/// The text of the pipeline stages before `cmd` (`commands[idx]`, a later
/// stage of a pipeline): from the start of stage 0 to the end of the stage
/// right before `cmd`, each stage found as the nearest earlier command of the
/// same pipeline whose gap to the next stage is exactly `|`. `None` when any
/// stage cannot be placed so.
fn upstream_stages(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
) -> Option<String> {
    let Context::Pipeline { pos, len } = cmd.context else {
        return None;
    };
    if pos == 0 {
        return None;
    }
    let mut next_start = cmd.span.start;
    let mut j = idx;
    let mut start = None;
    let mut end = None;
    for want in (0..pos).rev() {
        let (at, stage) = commands
            .get(..j)?
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| c.context == (Context::Pipeline { pos: want, len }))?;
        if stage.span.end > next_start || text.get(stage.span.end..next_start)?.trim() != "|" {
            return None;
        }
        end = end.or(Some(stage.span.end));
        next_start = stage.span.start;
        start = Some(stage.span.start);
        j = at;
    }
    Some(text.get(start?..end?)?.to_string())
}

fn stdin_phrase(src: &StdinSource) -> String {
    match src {
        StdinSource::Inherited => "the inherited stdin".into(),
        StdinSource::Literal(_) => "a literal stdin".into(),
        StdinSource::FromCommand => "another command's output".into(),
        StdinSource::Fd(_) => "a file descriptor".into(),
        StdinSource::File(Value::Literal(p)) => format!("the file `{p}`"),
        StdinSource::File(Value::Undetermined(r)) => format!("a file ({r})"),
        StdinSource::Undetermined(r) => format!("an undetermined stdin ({r})"),
    }
}

#[derive(Clone, Copy)]
enum Runner<'a> {
    /// `bash x.sh` etc.: the body is that shell's program.
    Shell(&'a str),
    /// `./x.sh`: the shebang decides.
    Direct,
}

/// A path with its `.` components removed (`./x.sh` == `x.sh`); `None` with
/// a `..` component.
fn normalise(p: &str) -> Option<String> {
    let abs = p.starts_with('/');
    let mut parts = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c => parts.push(c),
        }
    }
    let joined = parts.join("/");
    Some(if abs { format!("/{joined}") } else { joined })
}

fn top(c: &SimpleCommand) -> bool {
    c.context == Context::TopLevel
}

/// `text[a..b]` with every here-document body inside it removed.
fn gap(text: &str, commands: &[SimpleCommand], a: usize, b: usize) -> Option<String> {
    if a > b {
        return None;
    }
    let mut out = String::new();
    let mut pos = a;
    let mut bodies: Vec<std::ops::Range<usize>> = commands
        .iter()
        .flat_map(|c| c.redirects.iter())
        .filter_map(|r| match &r.target {
            RedirTarget::HereDoc(h) => Some(h.body_span.clone()),
            _ => None,
        })
        .filter(|s| s.start >= a && s.end <= b)
        .collect();
    bodies.sort_by_key(|s| s.start);
    for s in bodies {
        if s.start < pos {
            return None;
        }
        out.push_str(text.get(pos..s.start)?);
        pos = s.end;
    }
    out.push_str(text.get(pos..b)?);
    Some(out)
}

fn is_and_join(g: &str) -> bool {
    g.trim() == "&&"
}

/// The determined whole-file body `w` writes and the path it writes it to.
fn written_body(w: &SimpleCommand) -> Option<(String, String)> {
    let mut target = None;
    let mut heredoc_or_string = false;
    for r in &w.redirects {
        match r.op {
            RedirOp::Out | RedirOp::Clobber if matches!(r.fd, None | Some(1)) => {
                if target.is_some() {
                    return None;
                }
                match &r.target {
                    RedirTarget::Path(Value::Literal(p)) => target = Some(p.clone()),
                    _ => return None,
                }
            }
            RedirOp::HereDoc | RedirOp::HereString => heredoc_or_string = true,
            _ => return None,
        }
    }
    let target = target?;
    let Ok(argv) = literals(&w.argv) else {
        return None; // not a determined writer: no exception, Undetermined
    };
    let body = match argv.as_slice() {
        ["cat"] | ["cat", "-"] if heredoc_or_string => match &w.stdin {
            StdinSource::Literal(b) => b.clone(),
            _ => return None,
        },
        ["echo", rest @ ..] if !heredoc_or_string => {
            if rest.first().is_some_and(|a| is_echo_option(a))
                || rest.iter().any(|a| a.contains('\\'))
            {
                return None;
            }
            format!("{}\n", rest.join(" "))
        }
        ["printf", fmt] if !heredoc_or_string => {
            if fmt.contains('%') || fmt.replace("\\n", "").contains('\\') {
                return None;
            }
            fmt.replace("\\n", "\n")
        }
        _ => return None,
    };
    Some((body, target))
}

/// True when `commands[w]` (top-level) starts a list or is reached from the
/// start of its list by `&&` only.
fn starts_and_chain(text: &str, commands: &[SimpleCommand], w: usize) -> bool {
    let Some(cur) = commands.get(w) else {
        return false;
    };
    let prev = (0..w).rev().find(|&j| commands.get(j).is_some_and(top));
    let Some(p) = prev else {
        return text
            .get(..cur.span.start)
            .is_some_and(|s| s.trim().is_empty());
    };
    let Some(pc) = commands.get(p) else {
        return false;
    };
    let Some(g) = gap(text, commands, pc.span.end, cur.span.start) else {
        return false;
    };
    if is_and_join(&g) {
        return starts_and_chain(text, commands, p);
    }
    // A list separator: `;` or a newline, with only the previous command's
    // here-document terminator lines besides.
    let delims: Vec<String> = pc
        .redirects
        .iter()
        .filter(|r| r.op == RedirOp::HereDoc)
        .filter_map(|r| text.get(r.span.clone()))
        .map(|s| {
            s.trim_start_matches(|c: char| c.is_ascii_digit())
                .trim_start_matches("<<")
                .trim_start_matches('-')
                .trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string()
        })
        .collect();
    let rest: String = g
        .lines()
        .filter(|l| !delims.iter().any(|d| l.trim() == d))
        .collect::<Vec<_>>()
        .join("\n");
    let t = rest.trim();
    (t.is_empty() && g.contains('\n')) || t == ";"
}

/// The written-then-run exception (module doc). `None` = it does not apply.
fn written_then_run(
    text: &str,
    commands: &[SimpleCommand],
    run: usize,
    path: &Value,
    runner: Runner<'_>,
    judge: &Probes<'_>,
) -> Option<Decision> {
    let Value::Literal(p) = path else { return None };
    let want = normalise(p)?;
    let run_cmd = commands.get(run)?;
    if !top(run_cmd) {
        return None;
    }
    let mut cur = run;
    loop {
        let prev = (0..cur).rev().find(|&j| commands.get(j).is_some_and(top))?;
        let (pc, cc) = (commands.get(prev)?, commands.get(cur)?);
        if !is_and_join(&gap(text, commands, pc.span.end, cc.span.start)?) {
            return None;
        }
        if let Some((body, target)) = written_body(pc) {
            if normalise(&target)? != want {
                return None;
            }
            if !starts_and_chain(text, commands, prev) {
                return None;
            }
            return Some(judge_body(&body, runner, judge));
        }
        let is_chmod = pc.redirects.is_empty()
            && pc.argv.first().map(literal) == Some(Ok("chmod"))
            && pc.argv.iter().all(|w| literal(w).is_ok());
        if !is_chmod {
            return None;
        }
        cur = prev;
    }
}

/// The shell a directly executed body runs under: its shebang's, `sh`
/// without one; `None` for a non-shell (or unreadable) shebang.
fn shebang_shell(body: &str) -> Option<&str> {
    let Some(line) = body.lines().next().and_then(|l| l.strip_prefix("#!")) else {
        return Some("sh");
    };
    let mut words = line.split_whitespace();
    let first = basename(words.next()?);
    let prog = if first == "env" {
        basename(words.next()?)
    } else {
        first
    };
    (family(prog) == Some(Family::Shell)).then_some(prog)
}

fn judge_body(body: &str, runner: Runner<'_>, judge: &Probes<'_>) -> Decision {
    let shell = match runner {
        Runner::Shell(s) => s,
        Runner::Direct => match shebang_shell(body) {
            Some(s) => s,
            None => {
                return undetermined(
                    "the written file is run by a non-shell interpreter named in its shebang",
                )
            }
        },
    };
    let active = JUDGE_DEPTH.with(Cell::get);
    if active >= MAX_DEPTH {
        return undetermined("bodies judged as programs are nested too deeply");
    }
    JUDGE_DEPTH.with(|d| d.set(active + 1));
    let quoted = format!("'{}'", body.replace('\'', "'\\''"));
    let verdict = (judge.judge)(&format!("{shell} -c {quoted}"));
    JUDGE_DEPTH.with(|d| d.set(active));
    verdict
}

/// `bash -c` / `sh -c` with no other word: see the caller.
fn dash_c_alone(args: &[Word]) -> bool {
    matches!(args, [only] if literal(only).is_ok_and(|v| v == "-c"))
}

// ------------------------------------------------- T3: noexec syntax check

/// True when the shell options before the first operand are only short-flag
/// clusters of `n` (noexec) and the harmless `x` / `v` / `e` / `u`, with at
/// least one `n` (ruling 2026-11-18 T3). `-ni` (bash ignores `-n` when
/// interactive), `-c`, `-s`, `+n`, `-o`, long options and anything
/// undetermined are not this shape: the caller's normal reading decides
/// (`bash -n -c BODY` judges BODY as if it ran). An `-n` AFTER the program
/// file is a script argument and is never reached here.
fn noexec_only(args: &[Word]) -> bool {
    let mut saw_n = false;
    for w in args {
        let Ok(v) = literal(w) else { return false };
        if v == "--" || v == "-" || !v.starts_with('-') {
            break;
        }
        let flags = &v[1..];
        if flags.starts_with('-') || !flags.chars().all(|c| "nxveu".contains(c)) {
            return false;
        }
        saw_n |= flags.contains('n');
    }
    saw_n
}

// ------------------------------------- T1: tracked and unmodified program file

/// For the T1 exception, the program file must be the first argument of a
/// perl / ruby / node (no option before it: `-I`, `-M`, `-r` load other
/// code); shell and python options were already validated by
/// [`program_source`].
fn file_operand_first(fam: Family, args: &[Word]) -> bool {
    match fam {
        Family::Shell | Family::Python => true,
        Family::PerlLike | Family::Node => args
            .first()
            .is_some_and(|w| literal(w).is_ok_and(|s| !s.starts_with('-'))),
    }
}

/// Environment variables that change WHICH program runs or what it loads
/// besides the file (interpreter search path, startup files, preloads).
fn injects(name: &str) -> bool {
    name == "PATH"
        || name == "ENV"
        || name == "SHELLOPTS"
        || name == "PS4"
        || name == "IFS"
        || ["PYTHON", "NODE", "PERL", "RUBY", "BASH", "LD_", "DYLD_"]
            .iter()
            .any(|p| name.starts_with(p))
}

/// Builtins / tools that set variables from `NAME=V` operands.
const DECLARERS: &[&str] = &["export", "declare", "typeset", "local", "readonly", "env"];

/// Commands that write no file except through their redirects.
const READ_ONLY: &[&str] = &[
    "echo", "printf", "pwd", "true", "false", ":", "test", "[", "ls", "cat", "head", "tail", "wc",
    "grep", "egrep", "fgrep", "rg", "cut", "tr", "diff", "cmp", "which", "type", "date", "sleep",
    "basename", "dirname", "realpath", "readlink", "stat", "cd", "unset",
];

/// Commands that write only files named in their operands.
const NAMED_WRITERS: &[&str] = &[
    "cp", "mv", "tee", "sed", "chmod", "chown", "chgrp", "ln", "install", "truncate", "touch",
    "rm", "rmdir", "mkdir",
];

/// `git` subcommands that change no work-tree file except through options
/// naming one (`--output=…`), which the operand check catches.
const GIT_READ_ONLY: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "rev-parse",
    "ls-files",
    "describe",
    "blame",
    "shortlog",
];

/// The written-file probe context.
struct Target<'a> {
    lex: String,
    real: String,
    base: &'a str,
    hook_cwd: &'a str,
    scope: &'a crate::scope::SafeRoots,
}

impl Target<'_> {
    /// Could the operand / redirect target `op` (relative to `cwd`) be the
    /// program file, an ancestor directory of it, or an alias of either?
    /// Anything not decidable is a hit.
    fn hit(&self, op: &str, cwd: &Value) -> bool {
        if op.contains(self.base) {
            return true;
        }
        let abs = if op.starts_with('/') {
            op.to_string()
        } else {
            match cwd {
                Value::Literal(c) => format!("{}/{op}", c.trim_end_matches('/')),
                Value::Undetermined(r) if r == super::eval::HOOK_CWD => {
                    format!("{}/{op}", self.hook_cwd.trim_end_matches('/'))
                }
                Value::Undetermined(_) => return true,
            }
        };
        let harness_core::verdict::Determination::Known(lex) =
            self.scope.lexical_absolute(&abs, None)
        else {
            return true;
        };
        let covers = |a: &str, p: &str| {
            a == p || a == "/" || p.starts_with(&format!("{}/", a.trim_end_matches('/')))
        };
        if covers(&lex, &self.lex) {
            return true;
        }
        match self.scope.resolve(&lex) {
            Some(real) => covers(&real, &self.real),
            None => true,
        }
    }

    /// May `c` write the program file? `run` = `c` is the run itself (only
    /// its redirects count).
    fn may_write(&self, c: &SimpleCommand, run: bool) -> bool {
        for r in &c.redirects {
            if matches!(
                r.op,
                RedirOp::Out
                    | RedirOp::Append
                    | RedirOp::Clobber
                    | RedirOp::InOut
                    | RedirOp::OutErr
                    | RedirOp::AppendOutErr
                    | RedirOp::DupOut
            ) {
                match &r.target {
                    // Already resolved against a literal cd; relative = the
                    // hook's cwd.
                    RedirTarget::Path(Value::Literal(p)) => {
                        let hook = Value::Undetermined(super::eval::HOOK_CWD.to_string());
                        if self.hit(p, &hook) {
                            return true;
                        }
                    }
                    RedirTarget::Path(Value::Undetermined(_)) => return true,
                    _ => {}
                }
            }
        }
        if run {
            return false;
        }
        let mut k = 0;
        loop {
            match unwrap_at(&c.argv, k) {
                Unwrapped::NotWrapper => break,
                Unwrapped::Nothing => return false,
                // A shell whose program is not on the line may write anything.
                Unwrapped::Undetermined(_) | Unwrapped::ImplicitShell => return true,
                Unwrapped::At(next) => k = next,
            }
        }
        let Some(first) = c.argv.get(k) else {
            return false;
        };
        let Ok(name) = literal(first) else {
            return true;
        };
        if name.contains('/') && !dirname(name).is_some_and(|d| SYSTEM_BIN_DIRS.contains(&d)) {
            return true;
        }
        let base = basename(name);
        let ops = c.argv.get(k + 1..).unwrap_or(&[]);
        let named = NAMED_WRITERS.contains(&base)
            || (base == "git"
                && ops
                    .iter()
                    .find_map(|w| literal(w).ok().filter(|s| !s.starts_with('-')))
                    .is_some_and(|s| GIT_READ_ONLY.contains(&s)));
        if READ_ONLY.contains(&base) {
            return false;
        }
        if !named {
            return true;
        }
        ops.iter().any(|w| match literal(w) {
            Ok(s) => self.hit(s, &c.cwd),
            Err(_) => true,
        })
    }
}

/// A variable that [`injects`] is set anywhere on the line (prefix
/// assignment, `env NAME=V`, `export NAME=V`, an assignment-only command), or
/// a declarer has an undetermined operand.
pub(super) fn sets_injecting_var(commands: &[SimpleCommand]) -> bool {
    sets_var_where(commands, |n, _| injects(n))
}

/// [`sets_injecting_var`] with `bad(name, literal value)` deciding which
/// assignment counts (`None` value = not a literal).
fn sets_var_where(commands: &[SimpleCommand], bad: impl Fn(&str, Option<&str>) -> bool) -> bool {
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
fn injects_beyond_system_path(name: &str, value: Option<&str>) -> bool {
    if name == "PATH" {
        return !value.is_some_and(|v| v.split(':').all(|d| SYSTEM_BIN_DIRS.contains(&d)));
    }
    injects(name)
}

/// Could any part of the line other than the run itself write the program
/// file `target` (the run's own redirects count)? The rule of
/// [`tracked_unmodified`]: commands after the run in the text are skipped only
/// when the run is top-level and the line has no loop or function.
fn line_may_write(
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
fn driver_trusted(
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
    };
    if target.base.is_empty() {
        return false;
    }
    !line_may_write(text, commands, run_cmd, run, &target)
}

/// The line has a loop or a function, so a command written AFTER the run in
/// the text may execute before a later iteration / call of it. Also read by
/// stage S5c (`s5.rs`, same-line import shadowing).
pub(super) fn has_loop_or_function(text: &str) -> bool {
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
fn tracked_unmodified(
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
