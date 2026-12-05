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
    /// Writes the file its output option names, or (name flag / `always_names`)
    /// the basename of each URL word, in its cwd.
    Download {
        out_short: char,
        out_long: &'static str,
        name_short: Option<char>,
        name_long: Option<&'static str>,
        always_names: bool,
    },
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
    // Run project code (conftest.py, npm lifecycle scripts, build.rs, test
    // binaries, linter plugins) and take output-file options (driver ruling
    // 2026-12-05).
    ("pytest", Effect::Anywhere),
    ("flake8", Effect::Anywhere),
    ("mypy", Effect::Anywhere),
    ("pylint", Effect::Anywhere),
    ("npm", Effect::Anywhere),
    ("cargo", Effect::Anywhere),
    ("go", Effect::Anywhere),
    ("yarn", Effect::Anywhere),
    ("pnpm", Effect::Anywhere),
    ("npx", Effect::Anywhere),
    ("tox", Effect::Anywhere),
    ("uv", Effect::Anywhere),
    ("py.test", Effect::Anywhere),
    ("bundle", Effect::Anywhere),
    ("gradle", Effect::Anywhere),
    ("mvn", Effect::Anywhere),
    ("ninja", Effect::Anywhere),
    ("cmake", Effect::Anywhere),
    ("cp", Effect::DestLast(false)),
    ("ln", Effect::DestLast(false)),
    ("install", Effect::DestLast(false)),
    ("rsync", Effect::DestLast(false)),
    ("mv", Effect::DestLast(true)),
    (
        "curl",
        Effect::Download {
            out_short: 'o',
            out_long: "--output",
            name_short: Some('O'),
            name_long: Some("--remote-name"),
            always_names: false,
        },
    ),
    (
        "wget",
        Effect::Download {
            out_short: 'O',
            out_long: "--output-document",
            name_short: None,
            name_long: None,
            always_names: true,
        },
    ),
];

/// Subcommands that leave the sources' content alone, by command word. For
/// `git` every other subcommand (`pull`, `checkout`, `reset`, `apply`, …) is
/// [`Effect::Anywhere`]. Tools that run project code (pytest, npm, cargo,
/// go, linters) are NOT here: they are `Anywhere` rows of [`COMMAND_EFFECTS`].
/// `git commit` (runs project hooks) and `git config` (`-f` / `--file` write
/// the named file) are NOT here either.
const SUBCOMMAND_NO_WRITE: &[(&str, &[&str])] = &[(
    "git",
    &[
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
        "describe",
        "grep",
        "shortlog",
        "tag",
    ],
)];

/// Options that make an otherwise reading command run another command (per
/// file, per event), by command word: such a command is `Anywhere`.
const RUNS_COMMAND_OPTIONS: &[(&str, &[&str])] = &[("rg", &["--pre"])];

/// The command word with the verb wrappers `command` / `builtin` peeled.
fn peeled_argv(sc: &SimpleCommand) -> &[super::Word] {
    let mut a = sc.argv.as_slice();
    while a.len() > 1 {
        let skip_opts = |a: &'_ [super::Word]| {
            a.iter()
                .skip(1)
                .take_while(|w| lit(&w.value).is_some_and(|s| s.starts_with('-')))
                .count()
        };
        match lit(&a[0].value) {
            Some("command" | "builtin") => a = &a[1 + skip_opts(a)..],
            // `timeout [OPTION]... DURATION CMD...`
            Some("timeout") if a.len() > 2 + skip_opts(a) => a = &a[2 + skip_opts(a)..],
            _ => break,
        }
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
            ".." => {
                if v.pop().is_none() && !p.starts_with('/') {
                    return None;
                }
            }
            c => v.push(c),
        }
    }
    Some((p.starts_with('/'), v))
}

/// `p` against the command's cwd `base` as an absolute path; `None` when a
/// relative `p` has no known cwd. A path with a `..` component is resolved
/// on the filesystem by `res` (a `..` is the REAL parent, user ruling, so a
/// symlink in front of it matters); one `res` cannot resolve is `None`.
fn place(p: &str, base: Option<&str>, res: &Resolver) -> Option<String> {
    let abs = if p.starts_with('/') {
        p.to_string()
    } else {
        base.map(|b| format!("{b}/{p}"))?
    };
    if abs.split('/').any(|c| c == "..") {
        res(&abs)
    } else {
        Some(abs)
    }
}

/// Resolves an absolute path with a `..` on the filesystem (`None`: cannot).
pub(crate) type Resolver<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// A venv directory name made only of `[A-Za-z0-9._-]` and `/`.
pub(super) fn venv_name_ok(d: &str) -> bool {
    !d.is_empty()
        && d.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
}

/// The cwd `sc` runs in as an absolute path: the literal one a `cd` set, or
/// the hook's cwd when no `cd` applies. `None` when it is undetermined.
fn cmd_cwd(sc: &SimpleCommand, hook_cwd: Option<&str>) -> Option<String> {
    match &sc.cwd {
        Value::Literal(p) => Some(p.clone()),
        // Any other undetermined cwd stays `None`: callers read `None` as
        // "cannot place" and treat the path as written (restrictive).
        Value::Undetermined(r) => hook_cwd
            .filter(|_| r.starts_with("cwd: the hook's cwd"))
            .map(str::to_string),
    }
}

/// A write to the absolute path `written` may change the absolute path `op`:
/// they are the same path or, unless `eq_only`, `written` is a directory
/// above `op`. A path that cannot be normalised is undeterminable: covered.
fn path_covers(written: &str, op: &str, eq_only: bool) -> bool {
    match (path_parts(written), path_parts(op)) {
        (Some((_, w)), Some((_, o))) => {
            if eq_only {
                w == o
            } else {
                o.starts_with(&w)
            }
        }
        _ => true,
    }
}

/// `commands[idx]` is `python -m venv D` (a relative literal `D` without
/// `..`) and the very next command sources `D/bin/activate`, the fixed file
/// the tool generates (driver ruling 2026-12-05, provisional, to be
/// confirmed by the user). Only this adjacent form is exempt.
pub(super) fn venv_then_activate(
    commands: &[SimpleCommand],
    idx: usize,
    args: &[super::Word],
) -> bool {
    let lits: Vec<&str> = args.iter().filter_map(|w| lit(&w.value)).collect();
    let ["-m", "venv", d] = lits.as_slice() else {
        return false;
    };
    let d = d.trim_end_matches('/');
    if !venv_name_ok(d) || d.starts_with(['/', '-']) || d.split('/').any(|c| c == "..") {
        return false;
    }
    let Some(next) = commands.get(idx + 1) else {
        return false;
    };
    let want = format!("{}/bin/activate", d.trim_start_matches("./"));
    dot_operand(next)
        .and_then(|w| lit(&w.value))
        .is_some_and(|f| f.trim_start_matches("./") == want)
}

/// `c` may replace the content of the file `op` (see [`COMMAND_EFFECTS`]).
///
/// `op` is the operand placed against the dot's cwd (`None` when that cannot
/// be done: every path written then counts). Every path the command writes
/// is placed against ITS cwd; one that cannot be placed counts as written.
/// `adjacent`: `c` is the command right before the dot.
fn may_write_path(
    c: &SimpleCommand,
    op: Option<&str>,
    hook_cwd: Option<&str>,
    res: &Resolver,
    adjacent: bool,
) -> bool {
    use super::RedirOp::*;
    let cwd = cmd_cwd(c, hook_cwd);
    // `w` (as the command's word) names a file or directory the command
    // writes: it covers `op`, or either path is undeterminable.
    let covers = |w: &str, eq_only: bool| match (place(w, cwd.as_deref(), res), op) {
        (Some(w), Some(o)) => path_covers(&w, o, eq_only),
        _ => true,
    };
    let argv = peeled_argv(c);
    if argv.iter().any(|w| lit(&w.value).is_none()) {
        return true;
    }
    for r in &c.redirects {
        if matches!(r.op, Out | Append | Clobber | InOut | OutErr | AppendOutErr) {
            match &r.target {
                RedirTarget::Path(Value::Literal(p)) if !covers(p, true) => {}
                RedirTarget::Path(_) => return true,
                _ => {}
            }
        }
    }
    let Some(head) = argv.first().and_then(|w| lit(&w.value)) else {
        return false;
    };
    let base = head.rsplit('/').next().unwrap_or(head);
    let args: Vec<&str> = argv[1..].iter().filter_map(|w| lit(&w.value)).collect();
    // `--output F` / `--output=F` is a write of F whatever the command is.
    for (i, a) in args.iter().enumerate() {
        let v = a.strip_prefix("--output=").or_else(|| {
            (*a == "--output")
                .then(|| args.get(i + 1).copied())
                .flatten()
        });
        if v.is_some_and(|v| covers(v, true)) {
            return true;
        }
    }
    if RUNS_COMMAND_OPTIONS.iter().any(|(n, opts)| {
        *n == base
            && args.iter().any(|a| {
                opts.iter()
                    .any(|o| a == o || a.starts_with(&format!("{o}=")))
            })
    }) {
        return true;
    }
    // `python3 -m venv D` / `virtualenv D` generate a fixed `bin/activate`:
    // the file sourced right after is the tool's own text (driver ruling
    // 2026-12-05, provisional); anything else under D is not known.
    let venv_dir = match args.as_slice() {
        ["-m", "venv", rest @ ..] if base.starts_with("python") => rest.last().copied(),
        rest if base == "virtualenv" => rest.last().copied(),
        _ => None,
    };
    if let Some(d) = venv_dir {
        let activate = format!("{}/bin/activate", d.trim_end_matches('/'));
        let named = |o: &str| {
            place(&activate, cwd.as_deref(), res).is_some_and(
                |a| matches!((path_parts(&a), path_parts(o)), (Some(x), Some(y)) if x == y),
            )
        };
        if adjacent && venv_name_ok(d) && op.is_some_and(named) {
            return false;
        }
        return covers(d, false);
    }
    if runs_other_code(head) {
        return true;
    }
    if let Some((_, subs)) = SUBCOMMAND_NO_WRITE.iter().find(|(n, _)| *n == base) {
        let sub = args.iter().find(|a| !a.starts_with('-'));
        if sub.is_some_and(|s| subs.contains(s)) {
            return false;
        }
        // Every other `git` subcommand may rewrite the work tree.
        if base == "git" {
            return true;
        }
    }
    let effect = COMMAND_EFFECTS
        .iter()
        .find(|(n, _)| *n == base)
        .map(|(_, e)| e);
    match effect {
        Some(Effect::NoContentWrite) => false,
        Some(Effect::Anywhere) => true,
        Some(Effect::Download {
            out_short,
            out_long,
            name_short,
            name_long,
            always_names,
        }) => {
            // Output files from the words: the `-o F` / `--output F` value,
            // and the URL basename for `-O` (or always, for wget, when no
            // output file is given). `-K FILE` / `--config` can say anything.
            let mut outs: Vec<&str> = Vec::new();
            let mut names = *always_names;
            let mut pos: Vec<&str> = Vec::new();
            let mut it = args.iter().copied();
            while let Some(a) = it.next() {
                if matches!(
                    a,
                    "-K" | "--config" | "-P" | "--directory-prefix" | "--output-dir"
                ) || a.starts_with("--config=")
                    || a.starts_with("--directory-prefix=")
                    || a.starts_with("--output-dir=")
                {
                    // The place of the output cannot be read from the words.
                    return true;
                } else if let Some(v) = a.strip_prefix(*out_long).and_then(|r| r.strip_prefix('='))
                {
                    outs.push(v);
                } else if a == *out_long {
                    outs.extend(it.next());
                } else if a.starts_with("--") {
                    if Some(a) == *name_long {
                        names = true;
                    }
                } else if let Some(cluster) = a.strip_prefix('-').filter(|c| !c.is_empty()) {
                    let mut chars = cluster.char_indices();
                    while let Some((i, ch)) = chars.next() {
                        if ch == *out_short {
                            let rest = &cluster[i + ch.len_utf8()..];
                            if rest.is_empty() {
                                outs.extend(it.next());
                            } else {
                                outs.push(rest);
                            }
                            break;
                        }
                        if Some(ch) == *name_short {
                            names = true;
                        }
                    }
                } else {
                    pos.push(a);
                }
            }
            if outs.iter().any(|o| covers(o, false)) {
                return true;
            }
            let remote_name = names && (outs.is_empty() || name_short.is_some());
            remote_name
                && pos.iter().any(|u| {
                    let b = u.split(['?', '#']).next().unwrap_or(u);
                    let b = b.trim_end_matches('/').rsplit('/').next().unwrap_or(b);
                    covers(if b.is_empty() { "index.html" } else { b }, false)
                })
        }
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
            written.iter().any(|w| covers(w, false))
        }
        // Unlisted command: a word naming the file or a directory above it
        // (`of=f`, `--out=f`, `-C d`, a bare `d`) may be written; commands
        // known to only read are rows of the table above.
        None => args.iter().any(|a| {
            let w = if a.starts_with('-') || a.contains('=') {
                a.split_once('=').map_or("", |(_, v)| v)
            } else {
                a
            };
            !w.is_empty() && covers(w, false)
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
pub(crate) fn source_unknown_content(
    text: &str,
    cmds: &[SimpleCommand],
    hook_cwd: Option<&str>,
    res: &Resolver,
) -> Option<String> {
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
        let op_abs = cmd_cwd(d, hook_cwd).and_then(|b| place(op, Some(&b), res));
        let d_idx = cmds.iter().position(|c| std::ptr::eq(c, d));
        for (i, c) in cmds.iter().enumerate() {
            if std::ptr::eq(c, d) || is_dot(c) || c.argv.is_empty() && c.redirects.is_empty() {
                continue;
            }
            let adjacent = d_idx.is_some_and(|k| k > 0 && k - 1 == i);
            let before = loop_word || c.span.start < d.span.start || (parallel(d) && parallel(c));
            if !before || known_content_writer(c) {
                continue;
            }
            if may_write_path(c, op_abs.as_deref(), hook_cwd, res, adjacent) {
                return Some(op.to_string());
            }
        }
    }
    None
}
