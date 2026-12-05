//! When the r21 exemption (`. "$HOME/.cargo/env"` is rustup's PATH setup and
//! runs no text of the line, [`super::is_rustup_env_source`]) no longer
//! holds. Backlog 92f4a28d: the exemption assumed `~/.cargo/env` is the file
//! rustup wrote, but an earlier command of the SAME line can replace it
//! (`ln -sf /dev/stdin ~/.cargo/env`, `cp evil.sh ~/.cargo/env`) or feed the
//! sourced stdin (`exec 0<<< '…'`), so the `.` would run line text.
//!
//! The rule is an ALLOWLIST (no per-writer denylist: `env ln`, `nice ln`,
//! `find -exec ln`, `tar -C ~`, `curl -o` … are endless): the exemption holds
//! only if EVERY earlier simple command of the line (all segments, subshells,
//! groups) is one of a few commands read below as writing nothing
//! ([`known_pure`]). Anything else — an unknown command, any wrapper, a
//! redirect to an undeterminable or cargo-env-like target, a `HOME`
//! assignment, an interpreter — drops it; a bare `. "$HOME/.cargo/env"`
//! stays exempt. `source` is read exactly like `.`.
//!
//! [`tainted_by`] is one command's part, read in order by the evaluator;
//! [`line_tainted`] is the whole line's, read by the relink layer through
//! [`super::targets`].

use super::{is_rustup_env_source, RedirOp, RedirTarget, SimpleCommand, Value};

/// A literal that may name `~/.cargo/env`, the directory it lives in, or the
/// file by its last component alone (`cd ~/.cargo; mkdir env`).
fn may_name_cargo_env(p: &str) -> bool {
    p.contains(".cargo") || p.trim_end_matches('/').rsplit('/').next() == Some("env")
}

/// A word that is not a literal, or may name `~/.cargo/env`.
fn word_taints(v: &Value) -> bool {
    match v {
        Value::Undetermined(_) => true,
        Value::Literal(p) => may_name_cargo_env(p),
    }
}

fn lit(v: &Value) -> Option<&str> {
    // `None` is "not a literal": every caller reads it as NOT known-pure
    // (`is_some_and`), never as a determined empty value.
    let Value::Literal(s) = v else {
        return None;
    };
    Some(s.as_str())
}

/// `sc` is a `.` / `source` of one operand spelled as the cargo env file
/// (`"$HOME/.cargo/env"`, `~/.cargo/env`, …), whatever it evaluates to.
pub(crate) fn is_cargo_env_dot(sc: &SimpleCommand) -> bool {
    matches!(sc.argv.as_slice(),
        [dot, f] if matches!(lit(&dot.value), Some("." | "source")) && f.raw.contains(".cargo/env"))
}

/// Commands read as writing no file, running no program and rebinding no
/// stdin, judged only from the AST (all the words must be literals that do
/// not name the cargo env file):
///
/// * `cd`, `true`, `false`, `:`, `pwd`, `test`, `[`, `echo`, and the readers
///   `cat`, `ls`, `head`, `tail`, `wc`: no file effect (their output goes
///   where a checked redirect sends it);
/// * `printf` without `-v` (`-v` assigns a shell variable);
/// * `export` of names other than `HOME`;
/// * `mkdir` of paths that do not name the cargo env file;
/// * `git status|log|diff|show|stash|rev-parse` without an `--output`
///   option: they read the repository or move its work tree, never `~/.cargo`
///   unless a word names it.
fn pure_head(sc: &SimpleCommand) -> bool {
    let Some(head) = sc.argv.first().and_then(|w| lit(&w.value)) else {
        return false;
    };
    let args = &sc.argv[1..];
    match head {
        "cd" | "true" | "false" | ":" | "pwd" | "test" | "[" | "echo" => true,
        // Readers with no option that writes a file: their only write is a
        // redirect, which `known_pure` checks.
        "cat" | "ls" | "head" | "tail" | "wc" => true,
        "printf" => args
            .iter()
            // `-v NAME` and the attached `-vNAME` both assign a variable.
            .all(|w| lit(&w.value).is_some_and(|s| !s.starts_with("-v"))),
        "export" => args.iter().all(|w| {
            lit(&w.value).is_some_and(|s| s.split('=').next() != Some("HOME") && s != "-n")
        }),
        "mkdir" => args.iter().all(|w| !word_taints(&w.value)),
        "git" => {
            args.first().and_then(|w| lit(&w.value)).is_some_and(|s| {
                matches!(
                    s,
                    "status" | "log" | "diff" | "show" | "rev-parse" | "stash"
                )
            }) && stash_ok(args)
                && args.iter().all(|w| {
                    !word_taints(&w.value)
                        && !lit(&w.value).is_some_and(|s| s.starts_with("--output"))
                })
        }
        _ => false,
    }
}

/// `git stash` restores no stashed content: bare, or `list` / `show` / `push`
/// / `save` / `drop` / `clear`. `pop`, `apply`, `branch` and any other form
/// rewrite the tree from content the line does not show (a dotfiles repo at
/// `HOME`), so they are not pure. Other git subcommands pass.
fn stash_ok(args: &[super::Word]) -> bool {
    if args.first().and_then(|w| lit(&w.value)) != Some("stash") {
        return true;
    }
    match args.get(1) {
        None => true,
        Some(w) => lit(&w.value)
            .is_some_and(|s| matches!(s, "list" | "show" | "push" | "save" | "drop" | "clear")),
    }
}

/// `sc` writes nothing that can change what `. "$HOME/.cargo/env"` runs.
fn known_pure(sc: &SimpleCommand) -> bool {
    // `HOME=… cmd` / `HOME=…` rebinds what `$HOME` names.
    if sc.assignments.iter().any(|(n, _)| n == "HOME") {
        return false;
    }
    for r in &sc.redirects {
        // `exec`-style stdin rebinding is not a pure command's business, and
        // an output redirect must name a determined, non-cargo-env file.
        if matches!(
            r.op,
            RedirOp::Out
                | RedirOp::Append
                | RedirOp::Clobber
                | RedirOp::InOut
                | RedirOp::OutErr
                | RedirOp::AppendOutErr
        ) {
            if let RedirTarget::Path(v) = &r.target {
                let written = r.written.as_ref().unwrap_or(v);
                if word_taints(v) || word_taints(written) {
                    return false;
                }
            }
        }
    }
    // An assignment-only command: no program runs.
    if sc.argv.is_empty() {
        return true;
    }
    if let Value::Literal(c) = &sc.cwd {
        if may_name_cargo_env(c) {
            return false;
        }
    }
    pure_head(sc)
}

/// `sc`, run before an `. "$HOME/.cargo/env"`, may have changed what that
/// `.` sources or the stdin it reads.
pub(crate) fn tainted_by(sc: &SimpleCommand) -> bool {
    !is_rustup_env_source(sc) && !known_pure(sc)
}

/// The program of `text` holds the cargo env `.` / `source` inside a `for` /
/// `while` / `until` clause (the condition of a `while` / `until` included) or
/// a function body: there the next iteration / call runs it after the commands
/// that textually follow it. A loop elsewhere does not matter. Walked over the
/// parser's node types (`brush_parser::ast`); an unparsable text counts as
/// holding one.
fn dot_in_loop(text: &str) -> bool {
    match super::parse::parse(text) {
        Ok(program) => program
            .complete_commands
            .iter()
            .any(|l| list_has_dot(l, false)),
        Err(_) => true,
    }
}

use brush_parser::ast as bp;

/// `w` is the cargo env file named by a command word (inside a loop every
/// word is read, so a `$( . ~/.cargo/env )` of a loop body counts).
fn word_names_cargo_env(w: &bp::Word) -> bool {
    w.value.contains(".cargo/env")
}

fn list_has_dot(l: &bp::CompoundList, in_loop: bool) -> bool {
    l.0.iter().any(|item| {
        let and_or = &item.0;
        std::iter::once(&and_or.first)
            .chain(and_or.additional.iter().map(|a| match a {
                bp::AndOr::And(p) | bp::AndOr::Or(p) => p,
            }))
            .any(|p| p.seq.iter().any(|c| command_has_dot(c, in_loop)))
    })
}

fn command_has_dot(c: &bp::Command, in_loop: bool) -> bool {
    match c {
        bp::Command::Simple(s) => simple_has_dot(s, in_loop),
        bp::Command::Compound(cc, _) => compound_has_dot(cc, in_loop),
        // A function body runs when it is called, not where it is written.
        bp::Command::Function(f) => compound_has_dot(&f.body.0, true),
        // `[[ … ]]` runs no command (a `$( )` in it is not read: it is a word
        // of the test, outside every loop-order question this answers).
        bp::Command::ExtendedTest(..) => false,
    }
}

fn simple_has_dot(s: &bp::SimpleCommand, in_loop: bool) -> bool {
    let items = s
        .prefix
        .iter()
        .flat_map(|p| p.0.iter())
        .chain(s.suffix.iter().flat_map(|p| p.0.iter()));
    let words_hit = in_loop
        && (s.word_or_name.as_ref().is_some_and(word_names_cargo_env)
            || items.clone().any(|i| match i {
                bp::CommandPrefixOrSuffixItem::Word(w)
                | bp::CommandPrefixOrSuffixItem::AssignmentWord(_, w) => word_names_cargo_env(w),
                _ => false,
            }));
    words_hit
        || items.into_iter().any(|i| match i {
            bp::CommandPrefixOrSuffixItem::ProcessSubstitution(_, sub) => {
                list_has_dot(&sub.list, in_loop)
            }
            _ => false,
        })
}

fn compound_has_dot(c: &bp::CompoundCommand, in_loop: bool) -> bool {
    use bp::CompoundCommand as C;
    match c {
        C::Arithmetic(_) => false,
        C::BraceGroup(b) => list_has_dot(&b.list, in_loop),
        C::Subshell(s) => list_has_dot(&s.list, in_loop),
        C::ForClause(f) => list_has_dot(&f.body.list, true),
        C::ArithmeticForClause(f) => list_has_dot(&f.body.list, true),
        C::WhileClause(w) | C::UntilClause(w) => {
            list_has_dot(&w.0, true) || list_has_dot(&w.1.list, true)
        }
        C::IfClause(i) => {
            list_has_dot(&i.condition, in_loop)
                || list_has_dot(&i.then, in_loop)
                || i.elses.iter().flatten().any(|e| {
                    e.condition.iter().any(|c| list_has_dot(c, in_loop))
                        || list_has_dot(&e.body, in_loop)
                })
        }
        C::CaseClause(c) => c
            .cases
            .iter()
            .any(|i| i.cmd.iter().any(|l| list_has_dot(l, in_loop))),
        C::Coprocess(p) => command_has_dot(&p.body, true),
    }
}

/// The line's cargo env `.` / `source` is not the exempt form (its operand
/// names another file, e.g. after `HOME=/tmp/x`), or some command before the
/// last one taints it.
pub(crate) fn line_tainted(text: &str, cmds: &[SimpleCommand]) -> bool {
    let dots: Vec<&SimpleCommand> = cmds.iter().filter(|c| is_cargo_env_dot(c)).collect();
    let Some(last) = dots.iter().map(|c| c.span.start).max() else {
        return false;
    };
    // Textual order is not run order inside a loop (the `.` of the next
    // iteration runs after the commands below it): with a loop on the line
    // the order is undetermined and the exemption is dropped. A function
    // definition already makes the whole analysis Undetermined.
    dot_in_loop(text)
        || dots.iter().any(|c| !is_rustup_env_source(c))
        || cmds.iter().any(|c| c.span.start < last && tainted_by(c))
}

// ---------------------------------------------------------------------------
// Plain `. FILE` / `source FILE` (backlog aa2fa8ac FP / cc960d8f fail-open).
//
// Same allowlist shape as the cargo env exemption above, for a sourced file
// that is NOT the cargo env: the `.` runs the text of FILE, which is judged
// on its own, so it does not make every later write's landing unknown — but
// only if no EARLIER command of the line could have written or replaced FILE
// (`cp unknown F; . F` runs unjudged text) or fed it through stdin. The
// earlier commands must all be one of a few commands read as writing no
// file ([`source_pure`]); anything else (an unknown command, a wrapper, an
// output redirect to anything but /dev/null) keeps the old, restrictive
// reading.
// ---------------------------------------------------------------------------

/// `sc` is `. FILE` / `source FILE` of one literal, non-device operand, with
/// no assignment and no redirection (so no stdin is rebound).
pub(crate) fn is_plain_file_dot(sc: &SimpleCommand) -> bool {
    if !sc.assignments.is_empty() || !sc.redirects.is_empty() {
        return false;
    }
    match sc.argv.as_slice() {
        [dot, f] if matches!(lit(&dot.value), Some("." | "source")) => lit(&f.value)
            .is_some_and(|p| !p.is_empty() && !p.starts_with("/dev/") && !p.starts_with("/proc/")),
        _ => false,
    }
}

/// A `sed` that only reads: options limited to `-n`/`-E`/`-r`, and a script
/// (the first operand) without a write / execute command or flag.
fn sed_reads_only(args: &[super::Word]) -> bool {
    let mut script_seen = false;
    for w in args {
        let Some(s) = lit(&w.value) else {
            return false;
        };
        if !script_seen {
            if s.starts_with('-') {
                if !matches!(s, "-n" | "-E" | "-r") {
                    return false;
                }
                continue;
            }
            script_seen = true;
            if s.contains(['w', 'W', 'e', 'E', 'r', 'R']) {
                return false;
            }
        } else if s.starts_with('-') && s != "-" {
            // An option after the script (GNU permutes): not read here.
            return false;
        }
    }
    script_seen
}

/// `sc` writes no file and rebinds no stdin: [`pure_head`] commands plus the
/// pure filters `grep`/`egrep`/`fgrep`/`cut`/`tr` and a read-only `sed`, whose
/// every output redirect goes to /dev/null.
fn source_pure(sc: &SimpleCommand) -> bool {
    if !sc.assignments.is_empty() {
        return false;
    }
    for r in &sc.redirects {
        if matches!(
            r.op,
            RedirOp::Out
                | RedirOp::Append
                | RedirOp::Clobber
                | RedirOp::InOut
                | RedirOp::OutErr
                | RedirOp::AppendOutErr
        ) && !matches!(&r.target, RedirTarget::Path(Value::Literal(p)) if p == "/dev/null")
        {
            return false;
        }
    }
    if sc.argv.is_empty() {
        return true;
    }
    match sc.argv.first().and_then(|w| lit(&w.value)) {
        Some("grep" | "egrep" | "fgrep" | "cut" | "tr") => {
            sc.argv.iter().all(|w| lit(&w.value).is_some())
        }
        Some("sed") => sed_reads_only(&sc.argv[1..]),
        _ => pure_head(sc),
    }
}

/// The line holds a plain-file `.` / `source` that is not provably safe: a
/// command before it is not [`source_pure`], it sits in a loop, or some `.`
/// of the line is not [`is_plain_file_dot`] (the cargo env form is read by
/// [`line_tainted`]). A line with no such `.` is not tainted.
pub(crate) fn source_line_tainted(text: &str, cmds: &[SimpleCommand]) -> bool {
    let dots: Vec<&SimpleCommand> = cmds
        .iter()
        .filter(|c| {
            !c.argv.is_empty()
                && matches!(
                    c.argv.first().and_then(|w| lit(&w.value)),
                    Some("." | "source")
                )
                && !is_cargo_env_dot(c)
        })
        .collect();
    let Some(last) = dots.iter().map(|c| c.span.start).max() else {
        return false;
    };
    // Textual order is not run order inside a loop: any loop word on the
    // line (a quoted one only errs restrictive) drops the exemption.
    text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|w| matches!(w, "for" | "while" | "until" | "select"))
        || dots.iter().any(|c| !is_plain_file_dot(c))
        || cmds.iter().any(|c| {
            c.span.start < last && !dots.iter().any(|d| std::ptr::eq(*d, c)) && !source_pure(c)
        })
}

// ---------------------------------------------------------------------------
// Sourcing content the line itself produced with a writer blastguard cannot
// model (backlog 1628e831). `source_line_tainted` only decides whether a
// LATER write has a determined landing; it never denies by itself, so
// `curl -o f URL; . f` or `. /dev/stdin < a` ran an unknown program with no
// write left on the line to trip it. Here the sourced content itself is
// judged: unknown content run as a program is Deny, undecidable included.
// ---------------------------------------------------------------------------

/// `sc` is a writer whose output content blastguard knows statically: a
/// command that writes no file ([`source_pure`]) or `echo` / `printf` of
/// literal words whose redirects are literal-path outputs.
fn known_content_writer(sc: &SimpleCommand) -> bool {
    if source_pure(sc) {
        return true;
    }
    if !sc.assignments.is_empty()
        || !matches!(
            sc.argv.first().and_then(|w| lit(&w.value)),
            Some("echo" | "printf")
        )
        || sc.argv.iter().any(|w| lit(&w.value).is_none())
    {
        return false;
    }
    sc.redirects.iter().all(|r| match r.op {
        RedirOp::Out | RedirOp::Append | RedirOp::Clobber => {
            matches!(&r.target, RedirTarget::Path(Value::Literal(_)))
        }
        _ => false,
    })
}

/// Heads that run code of their own (or run another command): what they
/// write cannot be read from the words, whether or not a word names the file.
fn runs_other_code(head: &str) -> bool {
    let base = head.rsplit('/').next().unwrap_or(head);
    matches!(
        base,
        "sh" | "bash"
            | "zsh"
            | "dash"
            | "ksh"
            | "eval"
            | "exec"
            | "env"
            | "command"
            | "builtin"
            | "xargs"
            | "nohup"
            | "nice"
            | "sudo"
            | "perl"
            | "ruby"
            | "node"
            | "source"
            | "."
    ) || base.starts_with("python")
}

/// What a command does to files, by command word (data, not per-shape
/// code): the words of a command not listed are only judged by the paths
/// they name.
enum Effect {
    /// Reads, inspects or changes metadata only: its words never name a
    /// file whose content it replaces.
    NoContentWrite,
    /// Writes anywhere under the tree, whatever its words say.
    Anywhere,
    /// The last positional word (or `-t DIR`) is written; with `true` every
    /// positional word is (a `mv` also removes its sources).
    DestLast(bool),
}

const COMMAND_EFFECTS: &[(&str, Effect)] = &[
    ("ls", Effect::NoContentWrite),
    ("stat", Effect::NoContentWrite),
    ("diff", Effect::NoContentWrite),
    ("cmp", Effect::NoContentWrite),
    ("grep", Effect::NoContentWrite),
    ("egrep", Effect::NoContentWrite),
    ("fgrep", Effect::NoContentWrite),
    ("rg", Effect::NoContentWrite),
    ("shellcheck", Effect::NoContentWrite),
    ("cat", Effect::NoContentWrite),
    ("head", Effect::NoContentWrite),
    ("tail", Effect::NoContentWrite),
    ("wc", Effect::NoContentWrite),
    ("file", Effect::NoContentWrite),
    ("readlink", Effect::NoContentWrite),
    ("realpath", Effect::NoContentWrite),
    ("dirname", Effect::NoContentWrite),
    ("basename", Effect::NoContentWrite),
    ("sha256sum", Effect::NoContentWrite),
    ("shasum", Effect::NoContentWrite),
    ("md5sum", Effect::NoContentWrite),
    ("chmod", Effect::NoContentWrite),
    ("chown", Effect::NoContentWrite),
    ("chgrp", Effect::NoContentWrite),
    ("touch", Effect::NoContentWrite),
    ("mkdir", Effect::NoContentWrite),
    ("which", Effect::NoContentWrite),
    ("test", Effect::NoContentWrite),
    ("[", Effect::NoContentWrite),
    ("tar", Effect::Anywhere),
    ("unzip", Effect::Anywhere),
    ("gunzip", Effect::Anywhere),
    ("gzip", Effect::Anywhere),
    ("bunzip2", Effect::Anywhere),
    ("xz", Effect::Anywhere),
    ("7z", Effect::Anywhere),
    ("patch", Effect::Anywhere),
    ("make", Effect::Anywhere),
    ("ninja", Effect::Anywhere),
    ("cmake", Effect::Anywhere),
    ("cp", Effect::DestLast(false)),
    ("ln", Effect::DestLast(false)),
    ("install", Effect::DestLast(false)),
    ("rsync", Effect::DestLast(false)),
    ("mv", Effect::DestLast(true)),
];

/// `git` subcommands that leave the work tree's file content alone; every
/// other subcommand (`pull`, `checkout`, `reset`, `apply`, …) is
/// [`Effect::Anywhere`].
const GIT_NO_CONTENT_WRITE: &[&str] = &[
    "add",
    "status",
    "log",
    "diff",
    "show",
    "rev-parse",
    "ls-files",
    "blame",
    "branch",
    "remote",
    "config",
    "commit",
    "describe",
    "grep",
    "shortlog",
    "tag",
];

/// The command word with the verb wrappers `command` / `builtin` peeled.
fn peeled_argv(sc: &SimpleCommand) -> &[super::Word] {
    let mut a = sc.argv.as_slice();
    while a.len() > 1 && matches!(lit(&a[0].value), Some("command" | "builtin")) {
        a = &a[1..];
    }
    a
}

/// The path operand of a `.` / `source` command, behind `command` /
/// `builtin` and a `--`; further words are positional parameters.
fn dot_operand(sc: &SimpleCommand) -> Option<&super::Word> {
    let a = peeled_argv(sc);
    if !matches!(a.first().and_then(|w| lit(&w.value)), Some("." | "source")) {
        return None;
    }
    let mut rest = a[1..].iter();
    let first = rest.next()?;
    if lit(&first.value) == Some("--") {
        rest.next()
    } else {
        Some(first)
    }
}

/// Lexical components of `p` and whether it is absolute; `None` when a `..`
/// makes the place undeterminable.
fn path_parts(p: &str) -> Option<(bool, Vec<&str>)> {
    let mut v = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c => v.push(c),
        }
    }
    Some((p.starts_with('/'), v))
}

/// A write to `written` may change `op`: they are the same path, or
/// `written` is a directory above `op`. Undeterminable (a `..`, or one
/// absolute and one relative path) is `undetermined`.
fn path_covers(written: &str, op: &str, undetermined: bool) -> bool {
    match (path_parts(written), path_parts(op)) {
        (Some((wa, w)), Some((oa, o))) if wa == oa => o.starts_with(&w),
        (Some(_), Some(_)) => undetermined,
        _ => true,
    }
}

/// `c` may replace the content of the file `op` (see [`COMMAND_EFFECTS`]).
fn may_write_path(c: &SimpleCommand, op: &str) -> bool {
    use super::RedirOp::*;
    let argv = peeled_argv(c);
    if argv.iter().any(|w| lit(&w.value).is_none()) {
        return true;
    }
    for r in &c.redirects {
        if matches!(r.op, Out | Append | Clobber | InOut | OutErr | AppendOutErr) {
            match &r.target {
                RedirTarget::Path(Value::Literal(p)) if !path_covers(p, op, true) => {}
                RedirTarget::Path(_) => return true,
                _ => {}
            }
        }
    }
    let Some(head) = argv.first().and_then(|w| lit(&w.value)) else {
        return false;
    };
    if runs_other_code(head) {
        return true;
    }
    let base = head.rsplit('/').next().unwrap_or(head);
    let args: Vec<&str> = argv[1..].iter().filter_map(|w| lit(&w.value)).collect();
    if base == "git" {
        let sub = args.iter().find(|a| !a.starts_with('-'));
        return !sub.is_some_and(|s| GIT_NO_CONTENT_WRITE.contains(s));
    }
    let effect = COMMAND_EFFECTS
        .iter()
        .find(|(n, _)| *n == base)
        .map(|(_, e)| e);
    match effect {
        Some(Effect::NoContentWrite) => false,
        Some(Effect::Anywhere) => true,
        Some(Effect::DestLast(all)) => {
            let mut pos: Vec<&str> = Vec::new();
            let mut dir: Option<&str> = None;
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if *a == "-t" {
                    dir = it.next().copied();
                } else if let Some(d) = a.strip_prefix("--target-directory=") {
                    dir = Some(d);
                } else if !a.starts_with('-') {
                    pos.push(a);
                }
            }
            let single_link = base == "ln" && pos.len() == 1 && dir.is_none();
            let written: Vec<&str> = if single_link {
                vec!["."]
            } else if let Some(d) = dir {
                vec![d]
            } else if *all {
                pos
            } else {
                pos.last().copied().into_iter().collect()
            };
            written.iter().any(|w| path_covers(w, op, true))
        }
        // Unknown command: only the paths its words name count (`-o f`,
        // `of=f`, `--output=f`, a bare `f`).
        None => args.iter().any(|a| {
            let w = if a.starts_with('-') || a.contains('=') {
                a.split_once('=').map_or("", |(_, v)| v)
            } else {
                a
            };
            !w.is_empty() && path_covers(w, op, false)
        }),
    }
}

/// Some plain-file `.` / `source` of the line (the cargo env form excluded)
/// runs text the line itself may have produced and blastguard cannot read:
///
/// * its operand is a device / proc path (stdin) fed from a file, a pipe, an
///   fd or something undetermined;
/// * or another command of the line, run before it (any command of a line
///   with a loop; a command of the same pipeline / background group, which
///   runs concurrently), is not a [`known_content_writer`] and may write the
///   operand: it names the operand's file name, has a word or redirect target
///   that is not a literal, or runs other code.
///
/// Returns the offending operand for the reason text.
pub(crate) fn source_unknown_content(text: &str, cmds: &[SimpleCommand]) -> Option<String> {
    use super::{Context, StdinSource};
    let is_dot = |c: &SimpleCommand| dot_operand(c).is_some() && !is_cargo_env_dot(c);
    let loop_word = text
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|w| matches!(w, "for" | "while" | "until" | "select"));
    let parallel =
        |c: &SimpleCommand| matches!(c.context, Context::Pipeline { .. } | Context::Background);
    for d in cmds.iter().filter(|c| is_dot(c)) {
        let Some(f) = dot_operand(d) else { continue };
        let Some(op) = lit(&f.value) else { continue };
        if op.starts_with("/dev/") || op.starts_with("/proc/") {
            if matches!(
                d.stdin,
                StdinSource::File(_)
                    | StdinSource::FromCommand
                    | StdinSource::Fd(_)
                    | StdinSource::Undetermined(_)
            ) {
                return Some(op.to_string());
            }
            continue;
        }
        for c in cmds {
            if std::ptr::eq(c, d) || is_dot(c) || c.argv.is_empty() && c.redirects.is_empty() {
                continue;
            }
            let before = loop_word || c.span.start < d.span.start || (parallel(d) && parallel(c));
            if !before || known_content_writer(c) {
                continue;
            }
            if may_write_path(c, op) {
                return Some(op.to_string());
            }
        }
    }
    None
}
