//! The Python judge for a QUOTED here-document body that `cat`/`tee` writes
//! to a literal `.py` file (user ruling 2026-11-08; the shape rule is
//! [`super::super::heredoc::python_file_here_document`]), and the
//! Python-tokenised redirect view of a body `python3 -` runs as its program
//! ([`python_redirect_view`]). Kept apart from
//! `interpreter.rs` for the file-size cap.
//!
//! Such a body is CODE (a later `python3 edit.py` runs it), so it is not data;
//! but the shell never parses it, so it is not shell lines either. Read line by
//! line as shell, a Python comment or docstring holding `` `git stash clear` ``
//! was denied as a command substitution, while
//! `subprocess.run(["git", "stash", "clear"])` followed by `python3 edit.py`
//! was allowed — the shell judge sees nothing harmful in Python syntax
//! (tests/quoted_heredoc_backtick_fp_20261108.rs).
//!
//! Here comments and string literals are inert; the calls that hand a command
//! to the OS, and the calls that remove or overwrite a path, are judged by the
//! shell rules applied to the equivalent command. What cannot be read
//! statically is an Ask. The Python reading never decides alone when the body
//! may also be read as shell (see [`PythonFileVerdict::also_shell`]).

use super::super::heredoc::HereDocumentParts;
use super::super::{
    is_assignment, is_shell, normalized_command, quote_aware_words, split_segments,
};
use super::judge::judge;
use super::literal_scan;
use super::{
    code_building_marker, is_code_interpreter, python_semantics as sem, shell_calls, Ctx, Decision,
};
use crate::facts::interpreter::{class, InterpreterFacts};

/// The Python judge's answer for one here-document body.
pub(in crate::detect) struct PythonFileVerdict {
    /// The verdict on the body read as a Python program.
    pub(in crate::detect) verdict: Decision,
    /// The body may ALSO be read as shell, so the caller must judge the whole
    /// command, body included, with the shell rules too and combine Deny over
    /// Ask over Allow. True when a target is not a `.py` file, or when a later
    /// line references a target other than as a direct python script argument
    /// ([`later_lines_run_only_with_python`]).
    pub(in crate::detect) also_shell: bool,
}

/// The verdict on the Python program `body` written to `targets`, or `None`
/// when the body must stay judged as shell lines only, exactly as before the
/// ruling: its first line is a `#!` line that does not name python (a script
/// for another interpreter).
///
/// The Python reading, Deny over Ask over Allow, on the body with its aliases
/// resolved ([`sem::bindings`] / [`sem::rewrite`]: `import subprocess as sp`,
/// `from os import system as s`, `s = os.system` — a call through the alias is
/// judged as a call of the original; `pty.spawn` and
/// `asyncio.create_subprocess_*` are judged as the `subprocess.run` /
/// `os.system` they equal):
///   * a body that cannot be tokenised as Python (an unterminated string, an
///     unbalanced bracket) is an Ask: string boundaries are unknown, so no
///     call in it can be shown inert;
///   * every OS-facing call is judged from its literal arguments by
///     [`shell_calls::program_call_verdict_keeping_argv_asks`]
///     (`os.system("…")` and `subprocess.run([...])` as the command they run,
///     an argv's Ask kept), on the raw body and on its code view (comments
///     and plain strings blanked, f-string `{…}` code kept), so a call inside
///     an f-string replacement field is judged too;
///   * a call whose command is computed ([`shell_calls::computed_shell_call`]:
///     `os.system(cmd)`) is an Ask;
///   * a [`super::code_building::CODE_BUILDING`] marker in the code view (`exec(`, `eval(`,
///     `__import__`, …) is an Ask: the text is not the program that runs;
///   * a runner referenced without being called (`f(os.system)`, a module
///     like `os` passed as a value; [`sem::escaped_runner`]) is an Ask;
///   * a path removed or overwritten ([`sem::filesystem_verdict`]:
///     `shutil.rmtree`, `os.remove`, `Path.unlink`, `open(p, 'w')`, …) is
///     judged as the equivalent `rm` / `>` command; a path it cannot resolve
///     statically is an Ask. A computed path is Allow only when provably
///     repo-scoped (user ruling 2026-11-08, `python_semantics/values.rs`): a
///     `for` target over `glob` / `Path.rglob` / `os.walk` / `os.listdir`
///     rooted at a repo-relative literal, `sys.argv[N]` when every run of the
///     file passes a repo-relative literal there ([`script_argv`]), or
///     `self.attr` stored from a constructor argument;
///   * a relative, star-from-runner or non-standard-library import
///     ([`sem::import_verdict`]) is an Ask: that module's code is not here;
///   * in a program that imports a DB-API driver, destructive or computed SQL
///     ([`sem::sql_verdict`]) is an Ask.
///
/// Text in a comment or in a plain string literal is never judged, so a
/// docstring that names `git stash clear` is Allow. A file written here and run
/// by a LATER, separate tool call is judged on that call's own text, as for
/// data files.
///
/// Relative paths are placed where the program runs: every command the judge
/// derives from the program (`rm p`, `: > p`, an `os.system` line) is judged
/// with `cd <dir> && ` before it (`Ctx::cwd_prefix`), so the shell rules'
/// own `cd` tracking places it (tests/subagent_heredoc_fp_20261108.rs added
/// the `cd <wt>;` head; before this a `cd /etc && … os.remove('hosts')` body
/// was judged as `rm hosts` in the session's directory and allowed). Only ONE
/// absolute `cd` operand with no `.` / `..` component, `~` or glob is
/// followed; any other `cd` before the reader, and any directory change on a
/// later line ([`later_lines_change_dir`]), puts [`UNPLACED_CWD`] there
/// instead, a `cd` the shell rules cannot resolve, so a relative path is
/// judged as after `cd "$X"` (the restrictive side).
pub(in crate::detect) fn python_file_body_verdict(
    parts: &HereDocumentParts,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Option<PythonFileVerdict> {
    let (body, after, targets) = (&parts.body, &parts.after, &parts.targets);
    let first = body.lines().next().unwrap_or("");
    if first.starts_with("#!") && !first.contains("python") {
        return None;
    }
    let also_shell = targets.iter().any(|t| !t.ends_with(".py"))
        || !later_lines_run_only_with_python(after, targets);
    let argv = script_argv(after, targets);
    let placed = placed_ctx(&parts.cds_before, later_lines_change_dir(after), ctx);
    Some(PythonFileVerdict {
        verdict: python_program_verdict(
            "the here-document writes a Python file",
            body,
            argv.as_ref(),
            depth,
            placed.as_ref().unwrap_or(ctx),
            literal_scan::Expansion::Unknown,
        ),
        also_shell,
    })
}

/// `ctx` with [`Ctx::cwd_prefix`] set to where a here-document's Python
/// program runs: `None` (the session's directory) when no `cd` runs before
/// the reader; `cd <dir> && ` for ONE [`plain_absolute_dir`] operand; and
/// [`UNPLACED_CWD`] for any other `cd` list, or when `unplaced` (a later line
/// may change the directory a later run starts in).
fn placed_ctx<'a>(cds_before: &[String], unplaced: bool, ctx: &Ctx<'a>) -> Option<Ctx<'a>> {
    let prefix = match cds_before {
        _ if unplaced => Some(UNPLACED_CWD.to_string()),
        [] => None,
        [dir] if plain_absolute_dir(dir) => Some(format!("cd {dir} && ")),
        _ => Some(UNPLACED_CWD.to_string()),
    };
    prefix.map(|p| Ctx {
        cwd_prefix: Some(p),
        ..ctx.clone()
    })
}

/// The Python reading of a QUOTED here-document body a bare Python
/// interpreter runs as its program (`python3 - <<'EOF'`; the shape is
/// [`super::super::heredoc::python_stdin_here_document`]'s), for the
/// stdin-program audit of `payload::analyze_interpreter_stdin_exec`.
pub(in crate::detect) struct PythonStdinReading {
    /// [`python_file_body_verdict`]'s Python reading of the body, with its
    /// relative paths placed after the `cd` that runs before the reader
    /// (tests/heredoc_system_harm_holes_20261111.rs case A:
    /// `cd /etc && python3 - <<'EOF'` / `open('hosts','w')` is `: > hosts`
    /// in `/etc`).
    pub(in crate::detect) verdict: Decision,
    /// True ONLY when the parser shows no string of the program can reach a
    /// shell or a process: the CODE of the body (literal text blanked) holds
    /// no [`super::SHELL_STRING_EXEC_MARKERS`] entry or dynamic-execution
    /// marker, and the body passes [`python_strings_never_reach_a_shell`]
    /// ([`python_literal_text_never_runs`]; a backtick or `compile fail` only
    /// inside a literal is that literal's text, backlog 8ff44387) — or the
    /// lexer shows it
    /// only prints to its stdout ([`python_program_only_prints`]), when a
    /// marker such as a bare backtick inside a literal is that literal's text,
    /// not a call (backlog b2330a21). The contents of its
    /// string literals are then data, not program text, so the caller's
    /// program-text scan (`interpreter_code_verdict`) does not descend into
    /// them as code (case G: a printed `"shutil.copy2('a','/etc/hosts')"`
    /// literal was denied as a write of `/etc/hosts`). The program text
    /// itself, literals as written included, is still scanned.
    pub(in crate::detect) strings_are_data: bool,
}

/// See [`PythonStdinReading`]. `None` when the body does not tokenise as
/// Python: string boundaries are unknown, so nothing changes and the caller
/// judges the raw body exactly as before.
pub(in crate::detect) fn python_stdin_body_reading(
    parts: &HereDocumentParts,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Option<PythonStdinReading> {
    let body = &*python_newlines(&parts.body);
    code_view(body)?;
    // The program runs before any later line, so only the `cd`s before the
    // reader place it.
    let placed = placed_ctx(&parts.cds_before, false, ctx);
    let verdict = python_program_verdict(
        "the here-document feeds a Python program on stdin",
        body,
        None,
        depth,
        placed.as_ref().unwrap_or(ctx),
        literal_scan::heredoc_text_is_unexpanded(&parts.without_body, &parts.after, depth),
    );
    Some(PythonStdinReading {
        verdict,
        strings_are_data: python_literal_text_never_runs(body) || python_program_only_prints(body),
    })
}

/// The Python judge's verdict on `body`, the program an `echo` / `printf`
/// writes to a file that a Python interpreter of the same command `cmd` may run
/// (`echo "import shutil; shutil.rmtree('/etc')" > x.py && python3 x.py`,
/// tests/echo_script_variants_20261111.rs V15; see
/// `super::super::echo_script_file`). The reading is
/// [`python_file_body_verdict`]'s, with no script arguments known. Relative
/// paths are placed in the session's directory, or not placed at all
/// ([`UNPLACED_CWD`]) when any word of `cmd` may change the directory
/// ([`later_lines_change_dir`]), wherever it stands.
pub(in crate::detect) fn python_written_program_verdict(
    shape: &str,
    body: &str,
    cmd: &str,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let placed = placed_ctx(&[], later_lines_change_dir(cmd), ctx);
    python_program_verdict(
        shape,
        body,
        None,
        depth,
        placed.as_ref().unwrap_or(ctx),
        literal_scan::Expansion::Unknown,
    )
}

/// The `cd` the Python judge puts before its derived commands when the
/// directory the program runs in is not known: an unset variable, which the
/// shell rules' `cd` tracking cannot resolve.
const UNPLACED_CWD: &str = "cd \"$BLASTGUARD_UNPLACED_CWD\" && ";

/// True for an absolute directory spelled with no `..` / `.` component, `~`,
/// glob or expansion: the one `cd` operand [`python_file_body_verdict`] follows.
fn plain_absolute_dir(dir: &str) -> bool {
    dir.starts_with('/')
        && !dir.contains(['~', '*', '?', '[', '$', '`', '\\', '\'', '"'])
        && dir.split('/').all(|c| c != ".." && c != ".")
}

/// True when a word of `after` (the lines after a written file's closing
/// delimiter) may change the directory a later run of the file starts in:
/// `cd`, `pushd` or `popd` (also after a `(` / `{`), or a `-C` / `--chdir`
/// option (`env -C`, `git -C`). A closed, restrictive check: such a run's
/// relative paths are then not placed at all.
fn later_lines_change_dir(after: &str) -> bool {
    quote_aware_words(after).iter().any(|w| {
        let w = w.trim_start_matches(['(', '{']);
        matches!(w, "cd" | "pushd" | "popd") || w.starts_with("-C") || w.starts_with("--chdir")
    })
}

/// The arguments of every run of the written file in `after` ([`sem::Argv`]),
/// or `None` when they are not all known: `after` holds no run, or a segment
/// that is not a direct python run of a target ([`python_script_word`]) — a
/// `cd`, another command, a `-m` / `-c` run, anything that might run the file
/// with other arguments.
fn script_argv(after: &str, targets: &[String]) -> Option<sem::Argv> {
    let names: Vec<&str> = targets
        .iter()
        .map(|t| t.rsplit('/').next().unwrap_or(t))
        .filter(|n| !n.is_empty())
        .collect();
    let mut runs = Vec::new();
    for seg in split_segments(after) {
        let words = quote_aware_words(&seg);
        if words.is_empty() {
            continue;
        }
        let k = python_script_word(&words)?;
        if !names.iter().any(|n| words[k].contains(n)) {
            return None;
        }
        runs.push(words[k + 1..].iter().map(|w| sem::argv_word(w)).collect());
    }
    (!runs.is_empty()).then_some(runs)
}

/// The Python reading of [`python_file_body_verdict`].
fn python_program_verdict(
    shape: &str,
    body: &str,
    argv: Option<&sem::Argv>,
    depth: usize,
    ctx: &Ctx<'_>,
    expansion: literal_scan::Expansion,
) -> Decision {
    let body = &*python_newlines(body);
    let refuse = || {
        let mut facts = InterpreterFacts::new(class::PYTHON_UNTOKENISABLE);
        facts.shape = shape.to_string();
        judge(&facts)
    };
    let Some(code) = code_view(body) else {
        return refuse();
    };
    let names = sem::bindings(&code);
    let raw = sem::rewrite(body, &names);
    let Some(code2) = code_view(&raw).map(|c| sem::rewrite(&c, &names)) else {
        return refuse();
    };
    let mut pending: Option<Decision> = None;
    let mut note = |d: Decision| -> Option<Decision> {
        match d {
            d @ Decision::Deny(_) => Some(d),
            a @ Decision::Ask(_) => {
                pending.get_or_insert(a);
                None
            }
            Decision::Allow => None,
        }
    };
    for text in [raw.as_str(), code2.as_str()] {
        let calls = shell_calls::program_call_verdict_keeping_argv_asks(text, depth, ctx);
        if let Some(d) = note(calls) {
            return d;
        }
        // The filesystem judge reads path LITERALS, and `code2` has every string
        // literal blanked to spaces: judged there, `Path("a/b").write_text(..)`
        // becomes a write to a whitespace-only path (`'> ' ...` with a blank
        // target, backlog 450b61db). Only the string-intact `raw` text carries
        // the real paths.
        if std::ptr::eq(text, raw.as_str()) {
            if let Some(d) = note(sem::filesystem_verdict(text, argv, depth, ctx)) {
                return d;
            }
        }
    }
    if let Some(call) = shell_calls::computed_shell_call(&code2) {
        let mut facts = InterpreterFacts::new(class::PYTHON_COMPUTED_COMMAND);
        facts.shape = shape.to_string();
        facts.call = call.to_string();
        note(judge(&facts));
    }
    if let Some(marker) = code_building_marker(&code).or_else(|| code_building_marker(&code2)) {
        let mut facts = InterpreterFacts::new(class::PYTHON_CODE_BUILDING);
        facts.shape = shape.to_string();
        facts.what = marker.to_string();
        note(judge(&facts));
    }
    if let Some(runner) = sem::escaped_runner(&code2) {
        let mut facts = InterpreterFacts::new(class::PYTHON_ESCAPED_RUNNER);
        facts.shape = shape.to_string();
        facts.call = runner.to_string();
        note(judge(&facts));
    }
    if let Some(d) = sem::import_verdict(&names) {
        note(relay_inner(shape, &d));
    }
    if let Some(d) = sem::sql_verdict(&raw, &names) {
        note(relay_inner(shape, &d));
    }
    // Bug 071cc2c6: a program the judge could not decide (a non-stdlib import such as
    // `plumbum`, a `__subclasses__()` walk, ...) is an Ask, and the mission filter resolves every
    // Ask to Allow -- so a program that spells a system path AND a verb must not stay an Ask:
    // the same literal scan as for `python3 -c` (policy section 3) makes it a system-harm Deny.
    // A program whose names cannot be read off its text is undetermined as well: an object
    // reached through the type graph (`().__class__.__base__.__subclasses__()`) and an
    // identifier mixing scripts (`os.ѕystem`, `os.𝐬ystem`, which Python's NFKC identifier rule
    // folds back to `system`).
    const NAME_WALKS: &[&str] = &[
        "__subclasses__",
        "__bases__",
        "__mro__",
        "__globals__",
        "__builtins__",
    ];
    let unreadable_names =
        NAME_WALKS.iter().any(|w| body.contains(w)) || crate::detect::has_mixed_script_word(body);
    if pending.is_some() || unreadable_names {
        if let Some(d) = literal_scan::judge_program_in("python", body, expansion) {
            return d;
        }
    }
    pending.unwrap_or(Decision::Allow)
}

/// Standard-library modules an inline Python program may import and still
/// have its string literals read as data by
/// [`python_strings_never_reach_a_shell`]: none of them runs a process or
/// loads code from a string (`os` is the exception that is admitted only
/// because every process-starting name of it is refused by
/// [`sem::references_runner`]). An allowlist with one effect, in
/// [`python_strings_never_reach_a_shell`] only: a program that imports any
/// other module (`ctypes`, `importlib`, `multiprocessing`, a third-party
/// module) makes that function answer `false`, i.e. this function does not
/// grant the "string literals are data" reading to it. That is NOT a verdict
/// on the program: a bare import is not a sink, and a closed set of sinks
/// decides the outcome elsewhere (user ruling 2026-11-20, 266b5ded) — e.g.
/// `python3 -c 'import multiprocessing; s="> T"; print(s)'` is Allow, as
/// observed in `scope_redirect_relaxation_boundaries_20261108`. A module that
/// is not in the standard library is separately an Ask from
/// `sem::import_verdict`.
const DATA_ONLY_MODULES: &[&str] = &[
    "sys",
    "os",
    "json",
    "re",
    "glob",
    "fnmatch",
    "pathlib",
    "collections",
    "itertools",
    "functools",
    "datetime",
    "time",
    "math",
    "textwrap",
    "string",
    "csv",
    "hashlib",
    "difflib",
    "statistics",
    "typing",
    "dataclasses",
    "enum",
    "unicodedata",
    "pprint",
    "tomllib",
    "struct",
    "operator",
    "heapq",
    "bisect",
];

/// True ONLY when the inline Python `program` (the text after `python3 -c`)
/// verifiably never hands one of its strings to a shell or a process, so a
/// shell `>` spelled inside one of them is data, not a redirect (#1626, user
/// ruling 2026-11-07). Every condition is read with the Python tokenizer, not
/// guessed from the shell spelling:
///   * the program tokenises ([`code_view`]): string and comment boundaries
///     are known. A program that does not tokenise answers `false`;
///   * no [`super::code_building::CODE_BUILDING`] marker in the raw text or in the code view
///     (`exec(`, `eval(`, `getattr(`, `__import__`, …);
///   * no relative import and no star import from a runner module, and every
///     imported module is in [`DATA_ONLY_MODULES`];
///   * with aliases resolved ([`sem::bindings`] / [`sem::rewrite`]), the code
///     references no process-starting name ([`sem::references_runner`]).
///
/// The caller additionally requires that no layer-0 payload carries a
/// shell-string or dynamic-execution marker anywhere (strings included).
pub(super) fn python_strings_never_reach_a_shell(program: &str) -> bool {
    let program = &*python_newlines(program);
    let Some(code) = code_view(program) else {
        return false;
    };
    if code_building_marker(program).is_some() || code_building_marker(&code).is_some() {
        return false;
    }
    let names = sem::bindings(&code);
    if names.relative
        || names.star_runner.is_some()
        || names
            .imported
            .iter()
            .any(|m| !DATA_ONLY_MODULES.contains(&m.as_str()))
    {
        return false;
    }
    sem::references_runner(&sem::rewrite(&code, &names)).is_none()
}

/// The only names a [`python_program_only_prints`] program may use: keywords
/// that only steer control flow or build values, builtins that only compute a
/// value, `print` and its `sep` / `end` / `flush` keywords. Deliberately absent: `open`, `input`, `exec`, `eval`, `compile`,
/// `getattr`, `vars`, `globals`, `type`, `help`, `breakpoint`, `__import__`,
/// `import` / `from` / `def` / `class` / `with` / `try` / `lambda`, and `file`
/// (`print(…, file=f)` writes elsewhere). A closed list: any other name keeps
/// the program out of that reading.
const PRINT_ONLY_NAMES: &[&str] = &[
    "if",
    "elif",
    "else",
    "for",
    "in",
    "while",
    "not",
    "and",
    "or",
    "is",
    "None",
    "True",
    "False",
    "pass",
    "break",
    "continue",
    "print",
    "sep",
    "end",
    "flush",
    "len",
    "str",
    "int",
    "float",
    "bool",
    "list",
    "dict",
    "tuple",
    "set",
    "frozenset",
    "range",
    "enumerate",
    "zip",
    "sorted",
    "reversed",
    "min",
    "max",
    "sum",
    "abs",
    "repr",
    "round",
    "any",
    "all",
    "chr",
    "ord",
    "hex",
    "bin",
    "oct",
    "divmod",
];

/// Attribute names a [`python_program_only_prints`] program may read: methods
/// of `str` / `bytes` / `list` / `dict`, none of which does I/O. A closed list:
/// `.write`, `.gi_frame`, `.f_globals` and every other attribute keep the
/// program out of that reading (an attribute of a generator, frame or
/// exception object can lead back to `open`).
const PRINT_ONLY_ATTRIBUTES: &[&str] = &[
    "join",
    "split",
    "rsplit",
    "strip",
    "lstrip",
    "rstrip",
    "upper",
    "lower",
    "replace",
    "format",
    "startswith",
    "endswith",
    "splitlines",
    "count",
    "find",
    "rfind",
    "index",
    "rindex",
    "partition",
    "rpartition",
    "center",
    "ljust",
    "rjust",
    "zfill",
    "title",
    "capitalize",
    "casefold",
    "swapcase",
    "isdigit",
    "isalpha",
    "isalnum",
    "isspace",
    "isupper",
    "islower",
    "removeprefix",
    "removesuffix",
    "encode",
    "decode",
    "hex",
    "append",
    "extend",
    "insert",
    "pop",
    "sort",
    "reverse",
    "copy",
    "remove",
    "clear",
    "items",
    "keys",
    "values",
    "get",
    "setdefault",
    "update",
];

/// True ONLY when the Python `program` provably has no effect but writing
/// text to its own stdout, read with the Python lexer ([`sem::lex`]), so no
/// string of it can reach a shell, a process or a file (backlog b2330a21: a
/// `print("x >> \`y\`")` body of `python3 - <<'EOF'` is not a redirect).
/// Every condition is positive, an allowlist:
///   * the program tokenises ([`code_view`]) and holds no f-string (its
///     replacement fields are code the lexer does not split into names);
///   * every name (keyword arguments included) is on [`PRINT_ONLY_NAMES`] or a
///     number, and every attribute is on [`PRINT_ONLY_ATTRIBUTES`]; no name or
///     attribute holds `__`. A name the program binds itself is NOT admitted:
///     a binding that does not run (`if False:` / `open = 1`) leaves the
///     builtin of that name in place, and Python folds a non-ASCII name to
///     ASCII (NFKC), so only the listed ASCII spellings pass. So there is no
///     import, no `open`, no `file=` and no runner, and every name only ever
///     holds a value built from those;
///   * every punctuation character is an ordinary operator or bracket (no
///     `@`, `` ` ``, `$`, `\`, `?`).
///
/// It says nothing about where that stdout goes: the caller must know the
/// reader's stdout is not redirected, piped or captured
/// ([`super::super::heredoc::python_stdin_here_document`]'s shape).
pub(in crate::detect) fn python_program_only_prints(program: &str) -> bool {
    only_prints_admitting(program, &[])
}

/// True ONLY when the parser shows that no string literal of the Python
/// `program` can reach a shell or a process, whatever text the literals hold
/// (backlog 8ff44387: a `python3 - <<'EOF'` body splicing Rust source with
/// backticks and `=> (` into a file through `open(p,'w')` had its literals
/// read as the shell redirect `> (` with an empty target). All of:
///   * the program tokenises ([`code_view`]), so literal boundaries are known;
///   * the CODE view (literal and comment text blanked; f-string replacement
///     fields kept as code) holds no [`super::SHELL_STRING_EXEC_MARKERS`]
///     entry and no dynamic-execution marker
///     ([`super::has_dynamic_code_execution`]);
///   * [`python_strings_never_reach_a_shell`] holds (code-building markers
///     checked in the raw text too, only data-only imports, no runner name).
///
/// A marker spelled only inside a literal (a backtick, `compile fail`) does
/// not refuse this reading: with no runner, executor or code-building name in
/// the code, the literal's text is a value. Read by
/// [`PythonStdinReading::strings_are_data`] and by the `python3 - <<'EOF'`
/// redirect view (`heredoc::python_stdin_redirect_view`). What the program does with it (`open(p,'w')`
/// and its resolved target) is judged by the Python judge, which reads the
/// full body; a later line that runs a written file is judged as shell.
pub(in crate::detect) fn python_literal_text_never_runs(program: &str) -> bool {
    let program = &*python_newlines(program);
    let Some(code) = code_view(program) else {
        return false;
    };
    !super::runs_shell_strings(&code)
        && !super::has_dynamic_code_execution(&code)
        && python_strings_never_reach_a_shell(program)
}

/// [`python_program_only_prints`], with the exact bare names `admitted` (a
/// whole Name token, not after a `.`) let through as well. The caller owns
/// what those names may do: this only says every OTHER token is print-only.
fn only_prints_admitting(program: &str, admitted: &[&str]) -> bool {
    let program = &*python_newlines(program);
    if code_view(program).is_none() {
        return false;
    }
    let toks = sem::lex(program);
    let number = |w: &str| w.chars().next().is_some_and(|c| c.is_ascii_digit());
    toks.iter().enumerate().all(|(k, t)| match t {
        sem::Tok::Str { fstring, .. } => !fstring,
        sem::Tok::Nl => true,
        sem::Tok::Punct(c) => "()[]{},:.=+-*/%<>!&|^~".contains(*c),
        sem::Tok::Name { text, .. } => {
            let after_dot = k > 0 && toks[k - 1] == sem::Tok::Punct('.');
            if !after_dot && admitted.contains(&text.as_str()) {
                return true;
            }
            if text.contains("__") {
                return false;
            }
            let mut parts = text.split('.');
            let head = parts.next().unwrap_or("");
            let head_ok = if after_dot {
                PRINT_ONLY_ATTRIBUTES.contains(&head)
            } else {
                number(head) || PRINT_ONLY_NAMES.contains(&head)
            };
            head_ok && parts.all(|p| number(p) || PRINT_ONLY_ATTRIBUTES.contains(&p))
        }
    })
}

/// Modules whose IMPORT into a `python -c` program means the program may run
/// the text on ITS stdin as Python: an interactive console or a debugger that
/// reads stdin, or the `builtins` namespace used to reach an executor by
/// string. Matched against the modules a program imports ([`sem::bindings`]'s
/// `imported`: an `import X`, `import X as y` or `from X import …`), so an
/// alias or a `from X import *` still counts. A CLOSED list; a module not on
/// it (`sys`, `json`, `re`, …) read as a value loader is not a match.
const STDIN_CONSOLE_MODULES: &[&str] = &[
    "code", "codeop", "pdb", "bdb", "_pyrepl", "pyrepl", "IPython", "ipdb", "pudb", "bpython",
    "ptpython", "builtins",
];

/// Builtins that execute text as code when CALLED as a bare name — not an
/// attribute such as `re.compile`, a dict key `d["compile"]`, or a plain
/// variable `code = …`: a program calling one can be fed `sys.stdin.read()`.
/// A CLOSED list. `__import__("code").interact()` is caught here, not by an
/// import statement.
const STDIN_EXEC_BUILTINS: &[&str] = &["exec", "eval", "compile", "breakpoint", "__import__"];

/// Bare names whose mere reference reaches code execution through a path that
/// cannot be followed statically — a name resolved from a string, or the
/// builtins namespace reachable without an import (`__builtins__["exec"](…)`,
/// `getattr(o, s)(…)`). The namespace accessors `globals` / `locals` / `vars`
/// are on it too: bound to a name (`g = globals; g()["exec"](input())`) they
/// reach `exec` without the call `exec(` ever appearing (backlog 0154ed31).
/// A reference counts as a reach — the head of a dotted name too
/// (`__builtins__.exec`) — unless [`dynamic_names_only_printed`] proves every
/// reference is a bare argument of the builtin `print` in a program with no
/// stdin reader (backlog 20261115: `python3 -c 'print(vars)'` never runs its
/// stdin). Judged restrictively: undetermined ⇒ stdin executes. A CLOSED list.
const STDIN_DYNAMIC_NAMES: &[&str] = &["getattr", "__builtins__", "globals", "locals", "vars"];

/// Sinks a [`STDIN_DYNAMIC_NAMES`] reference may be handed to without counting
/// as a reach: the builtin only writes the value's text to stdout and returns
/// `None`. A CLOSED list.
const PRINT_ONLY_SINKS: &[&str] = &["print"];

/// Whether every [`STDIN_DYNAMIC_NAMES`] reference in `program` is inert, so
/// the program cannot reach an executor through one. ALL of, read with the
/// Python lexer ([`sem::lex`]):
///   * (b) the program, those names aside, passes the print-only allowlist
///     ([`only_prints_admitting`]): no `input`, `sys`, `open`, `os`,
///     `fileinput`, import or f-string, so it has no stdin reader at all and
///     no other dynamic reach (an allowlist, not a list of readers);
///   * no [`PRINT_ONLY_SINKS`] name is rebound: each is followed by `(` (so
///     not `print = repr`, `for print in …`, `print, = …`);
///   * (a) each reference is a whole argument of a sink call
///     ([`printed_argument`]): `print(vars)`, `print(1, globals(), 2)`. A
///     subscript, attribute, argument-carrying call, alias, keyword or
///     starred argument, nesting in another bracket, or any other shape is not.
///
/// Anything else is `false` (undetermined ⇒ the caller counts a reach).
fn dynamic_names_only_printed(program: &str, toks: &[sem::Tok]) -> bool {
    if !only_prints_admitting(program, STDIN_DYNAMIC_NAMES) {
        return false;
    }
    toks.iter().enumerate().all(|(k, t)| match t {
        sem::Tok::Name { text, .. } if PRINT_ONLY_SINKS.contains(&text.as_str()) => {
            toks.get(k + 1) == Some(&sem::Tok::Punct('('))
        }
        sem::Tok::Name { text, .. } if STDIN_DYNAMIC_NAMES.contains(&text.as_str()) => {
            printed_argument(toks, k)
        }
        _ => true,
    })
}

/// Whether the Name at `toks[k]` is, alone or called with no argument
/// (`vars()`), one whole comma-separated argument of a bare
/// [`PRINT_ONLY_SINKS`] call: the token before it is `(` or `,`, the token
/// after it (or after its `()`) is `,` or `)`, and the innermost open bracket
/// enclosing it is the `(` of a sink call (not after a `.`).
fn printed_argument(toks: &[sem::Tok], k: usize) -> bool {
    let punct = |i: usize, c: char| toks.get(i) == Some(&sem::Tok::Punct(c));
    if k == 0 || !(punct(k - 1, '(') || punct(k - 1, ',')) {
        return false;
    }
    let mut after = k + 1;
    if punct(after, '(') && punct(after + 1, ')') {
        after += 2;
    }
    if !(punct(after, ',') || punct(after, ')')) {
        return false;
    }
    let mut depth = 0usize;
    for i in (0..k).rev() {
        match &toks[i] {
            sem::Tok::Punct(')' | ']' | '}') => depth += 1,
            sem::Tok::Punct(c @ ('(' | '[' | '{')) => {
                if depth > 0 {
                    depth -= 1;
                    continue;
                }
                let sink = i > 0
                    && matches!(&toks[i - 1], sem::Tok::Name { text, .. }
                        if PRINT_ONLY_SINKS.contains(&text.as_str()));
                return *c == '(' && sink && !(i > 1 && punct(i - 2, '.'));
            }
            _ => {}
        }
    }
    false
}

/// Whether a literal `python -c` program may run its stdin as a Python
/// program (an interactive console, a debugger, or `exec`/`eval`/`compile`
/// of what it reads).
///
/// Fail-closed: a program that does not tokenise ([`python_program_tokenises`])
/// is `true` (undetermined). Otherwise it matches only REAL references, read
/// with the Python lexer ([`sem::lex`]) so a word inside a string literal (a
/// dict key `d["code"]`), an attribute (`re.compile`, `json.load(…)["code"]`)
/// or a plain variable (`code = sys.stdin.read()`) is NOT a match. It is
/// `true` when:
///   * an `import` / `from … import` names a [`STDIN_CONSOLE_MODULES`] module
///     ([`sem::bindings`], aliases and `from … import` included);
///   * a bare-name call to a [`STDIN_EXEC_BUILTINS`] builtin (`exec(`, `eval(`,
///     `compile(` as a builtin rather than `re.compile`, `breakpoint(`,
///     `__import__(`);
///   * a reference to a [`STDIN_DYNAMIC_NAMES`] dynamic-execution reach (the
///     head of a dotted name included), unless [`dynamic_names_only_printed`]
///     shows every such reference is only printed by a program that has no
///     stdin reader (`print(vars)`, `print(globals())`); undetermined ⇒ `true`.
///
/// LIMIT (CLAUDE.md §4): detection is by static reference. A program that
/// reaches an executor through a path these closed lists do not name — a name
/// built by string concatenation then resolved off an object other than
/// `builtins` / `__builtins__`, say — is NOT caught here and is read as
/// treating stdin as data; the `builtins` / `__builtins__` / `getattr` / `globals` / `locals` / `vars` reaches
/// cover the dynamic shapes that are statically visible.
///
/// A CHILD process the program starts inherits its stdin
/// ([`child_process_may_read_stdin`], backlog 3da14bbd): the child can be an
/// interpreter, shell or REPL that runs that stdin as a program
/// (`os.system("python3 -m asyncio")`, `os.system("bash")`). A fully decoded
/// literal `os.system` / `os.popen` command is judged by its words, and a
/// word carrying an sh expansion, glob, brace or tilde metacharacter counts as
/// reading stdin; any other child
/// start (a computed command such as `os.system(input())`, an argv list,
/// `subprocess.*`) is undetermined and counts as reading stdin. Importing a
/// module (`import os`) or calling a non-starting function (`os.getcwd()`)
/// starts no child. LIMIT: a literal command naming a stdin-reading program
/// outside the closed shell / interpreter / [`STDIN_READING_PROGRAMS`] lists
/// is read as not reading stdin.
pub(in crate::detect) fn python_program_enters_stdin_console(program: &str) -> bool {
    let program = &*python_newlines(program);
    if !python_program_tokenises(program) {
        return true;
    }
    if sem::bindings(program)
        .imported
        .iter()
        .any(|m| STDIN_CONSOLE_MODULES.contains(&m.as_str()))
    {
        return true;
    }
    if child_process_may_read_stdin(program) {
        return true;
    }
    let toks = sem::lex(program);
    let mut dynamic = false;
    for (k, t) in toks.iter().enumerate() {
        let sem::Tok::Name { text, .. } = t else {
            continue;
        };
        // The lexer folds dotted access (`re.compile`) into one Name whose
        // text holds the `.`, and a method on a call result (`f().exec(…)`)
        // has a leading `.` token: neither is a bare builtin. The head of a
        // dotted name is still a bare reference (`__builtins__.exec`).
        if k > 0 && toks[k - 1] == sem::Tok::Punct('.') {
            continue;
        }
        if STDIN_DYNAMIC_NAMES.contains(&text.split('.').next().unwrap_or("")) {
            dynamic = true;
        } else if !text.contains('.')
            && STDIN_EXEC_BUILTINS.contains(&text.as_str())
            && toks.get(k + 1) == Some(&sem::Tok::Punct('('))
        {
            return true;
        }
    }
    dynamic && !dynamic_names_only_printed(program, &toks)
}

/// Programs, beyond the code interpreters and shells, that run text on their
/// stdin as code. A CLOSED list.
const STDIN_READING_PROGRAMS: &[&str] = &[
    "ipython", "ipython3", "irb", "pry", "bpython", "ptpython", "ipdb", "pudb", "pdb", "pdb3",
];

/// Whether `program` (which tokenises) starts a child process that may run
/// the program's own, inherited stdin as code. Names are read with the
/// program's aliases resolved ([`sem::bindings`] / [`sem::rewrite`]). The
/// child starts are read by [`sem::child_start_lines`]; an undetermined one,
/// or a `from <runner module> import *` (whose bare names are not resolved),
/// is `true`. Otherwise `true` iff some literal command line may read stdin
/// as code ([`shell_line_may_read_stdin`]).
fn child_process_may_read_stdin(program: &str) -> bool {
    let names = sem::bindings(program);
    if names.star_runner.is_some() {
        return true;
    }
    match sem::child_start_lines(&sem::rewrite(program, &names)) {
        None => true,
        Some(lines) => lines.iter().any(|l| shell_line_may_read_stdin(l)),
    }
}

/// Whether the shell command line `line`, run by a child that inherits stdin,
/// may run that stdin as code: some word of some segment is a code
/// interpreter, a shell or a [`STDIN_READING_PROGRAMS`] entry (after an exec
/// wrapper such as `env` or `nohup` too, since every word is checked), or a
/// word holds an expansion (`$`, a backquote) or an sh glob / brace / tilde
/// metacharacter (`*`, `?`, `[`, `{`, `~`) that can build one at run time
/// (`/bin/ba*`, `/bin/b?sh`, `{bash,}`): the run-time program is not the
/// written word, so the word check cannot resolve it. Conservative: such a
/// metacharacter counts even where sh would not expand it (inside quotes).
///
/// The sh that runs `line` can also read stdin as code itself (backlog
/// 3da14bbd follow-up, `os.system(". /dev/stdin")`): a word naming stdin or
/// an fd as a file (`/dev/stdin`, `/dev/fd/N`, `/proc/…/fd/N`), any word
/// `source` or `eval`, and a `.` in command position
/// ([`dot_in_command_position`]) count as reading stdin. Words are compared
/// with quotes and backslashes removed (`'.'`, `sour''ce`). Conservative:
/// `source` / `eval` / an fd path count wherever they appear (`grep eval`).
fn shell_line_may_read_stdin(line: &str) -> bool {
    split_segments(line).iter().any(|seg| {
        let words = quote_aware_words(seg);
        let bare: Vec<String> = words
            .iter()
            .map(|w| w.replace(['\'', '"', '\\'], ""))
            .collect();
        if dot_in_command_position(&bare) {
            return true;
        }
        words.iter().zip(&bare).any(|(w, b)| {
            if w.contains(['$', '`', '*', '?', '[', '{', '~']) {
                return true;
            }
            if matches!(b.as_str(), "source" | "eval")
                || b.contains("/dev/stdin")
                || b.contains("/dev/fd/")
                || (b.contains("/proc/") && b.contains("/fd/"))
            {
                return true;
            }
            let cmd = normalized_command(w);
            is_shell(&cmd)
                || is_code_interpreter(&cmd)
                || STDIN_READING_PROGRAMS.contains(&cmd.as_str())
        })
    })
}

/// Whether some word of a segment (`bare`: quotes and backslashes removed) is
/// `.` with only command-position prefixes before it: assignments (`X=1`),
/// options, a word holding `(`, or a closed list of prefix words (`command`,
/// `builtin`, `exec`, `time`, `nohup`, `env`, `!`, and the compound keywords).
/// `ls .` / `find . -name x` are not: `.` there is an operand.
fn dot_in_command_position(bare: &[String]) -> bool {
    const PREFIXES: &[&str] = &[
        "command", "builtin", "exec", "time", "nohup", "env", "!", "if", "then", "else", "elif",
        "do", "while", "until",
    ];
    for w in bare {
        if w == "." {
            return true;
        }
        let prefix = PREFIXES.contains(&w.as_str())
            || w.starts_with('-')
            || w.contains('(')
            || is_assignment(w);
        if !prefix {
            return false;
        }
    }
    false
}

/// True when `program` tokenises as Python ([`code_view`] is `Some`): every
/// string is closed and every bracket balanced. Read with Python's line
/// terminators ([`python_newlines`]): a bare CR inside a one-quote string ends
/// that string's line, as it does for CPython (a SyntaxError there).
pub(super) fn python_program_tokenises(program: &str) -> bool {
    code_view(&python_newlines(program)).is_some()
}

/// `src` with its line terminators translated the way CPython translates
/// them before its tokenizer reads a program: `\r\n` and a bare `\r` each
/// become `\n` (backlog a66c115c).
///
/// Observed (CPython 3.12.11, 2026-11-14, `python3 -c`, `python3 -` on stdin,
/// `python3 file.py` and `compile()` all alike): `import sys # x<CR>print(…)`
/// RUNS the `print` — the CR ends the comment; a CR between statements
/// separates them; `x = 1 + \<CR>2` is a line continuation; a CR inside a
/// triple-quoted string is the value `\n`; a CR inside a one-quote string is
/// "unterminated string literal"; a trailing CR is harmless. Form feed, `\x0b`
/// and U+2028 do NOT end a comment, so only CR is translated.
///
/// Every Python reading of a program (the lexers of `python_semantics`,
/// `shell_calls`, [`code_view`], the `#` comment strip, the inert-literal scan
/// and the shell pass over the program text of
/// [`super::interpreter_code_verdict`]) ends a line only at `\n`. Reading the
/// raw text, they took `os.chmod('/etc/hosts',0)` after `# x<CR>` as part of
/// the comment and allowed it. So every entry point of a Python program
/// translates first, and the readers below it see the lines CPython sees.
pub(in crate::detect) fn python_newlines(src: &str) -> std::borrow::Cow<'_, str> {
    if src.contains('\r') {
        std::borrow::Cow::Owned(src.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(src)
    }
}

/// `{shape}: {inner}` for an inner reader's finding, decided by the rules.
fn relay_inner(shape: &str, inner: &Decision) -> Decision {
    let mut facts = InterpreterFacts::new(class::PYTHON_FILE_RELAYED);
    facts.shape = shape.to_string();
    facts.detail = reason(inner).to_string();
    judge(&facts)
}

fn reason(d: &Decision) -> &str {
    match d {
        Decision::Deny(r) | Decision::Ask(r) => r,
        Decision::Allow => "",
    }
}

/// True when every later reference to a target in `after` (the command lines
/// after the closing delimiter) is the script argument of a python
/// interpreter ([`python_script_word`]: `python3 edit.py`, `env python3
/// edit.py`), or there is none. This is an allowlist: any other reference —
/// `sh edit.py`, `./edit.py`, `find … -name edit.py -exec`, `xargs`, `cat
/// edit.py | sh`, an unknown command — answers false, and the body is then
/// judged as shell too. A reference is a word holding a target's file name, or
/// a word with a glob character (it may name the file).
fn later_lines_run_only_with_python(after: &str, targets: &[String]) -> bool {
    let names: Vec<&str> = targets
        .iter()
        .map(|t| t.rsplit('/').next().unwrap_or(t))
        .filter(|n| !n.is_empty())
        .collect();
    split_segments(after).iter().all(|seg| {
        let words = quote_aware_words(seg);
        let refs: Vec<usize> = words
            .iter()
            .enumerate()
            .filter(|(_, w)| names.iter().any(|n| w.contains(n)) || w.contains(['*', '?', '[']))
            .map(|(k, _)| k)
            .collect();
        refs.is_empty()
            || (refs.len() == 1
                && (python_script_word(&words) == Some(refs[0])
                    || pytest_file_word(&words) == Some(refs[0])))
    })
}

/// The index of the file word of a segment that runs pytest on ONE file
/// through a python interpreter: [`python_script_word`]'s head (assignments,
/// `env`, `python3`, flag-only options), then `-m pytest`, then only the
/// option words `-q`/`-v`/`-x`/`-s` (combined, e.g. `-qx`) and
/// `--no-header`, and exactly one other word, the file. pytest imports that
/// file as a Python module, so its body is read as Python, never as shell.
/// `None` for every other shape (an option taking a value, two files, …).
fn pytest_file_word(words: &[String]) -> Option<usize> {
    let k = python_head_end(words)?;
    if words.get(k).map(String::as_str) != Some("-m")
        || words.get(k + 1).map(String::as_str) != Some("pytest")
    {
        return None;
    }
    // An fd duplication (`2>&1`) names no file; any other redirect word counts
    // as a file word, so the segment is refused.
    let fd_dup = |w: &str| {
        let rest = w.strip_prefix(|c: char| c.is_ascii_digit()).unwrap_or(w);
        rest.strip_prefix(">&")
            .is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()))
    };
    let option = |w: &str| {
        fd_dup(w)
            || w == "--no-header"
            || w.strip_prefix('-')
                .is_some_and(|f| !f.is_empty() && f.chars().all(|c| "qvxs".contains(c)))
    };
    let files: Vec<usize> = (k + 2..words.len())
        .filter(|&j| !option(&words[j]))
        .collect();
    match files.as_slice() {
        [file] if !words[*file].starts_with('-') => Some(*file),
        _ => None,
    }
}

/// The index of the script word of a segment that runs a python interpreter
/// on a script: leading `NAME=value` assignments, optionally `env` with only
/// assignments after it, then `python`, `python3` or `python3.N` (any
/// directory), then only flag-only options (`-u`, `-B`, …; never `-c`, `-m`,
/// `-W`, `-X` or `-`), then the script word. `None` for every other shape.
fn python_script_word(words: &[String]) -> Option<usize> {
    let k = python_head_end(words)?;
    let script = words.get(k)?;
    (!script.starts_with('-')).then_some(k)
}

/// The index just past the interpreter head of a python run: leading
/// `NAME=value` assignments, optionally `env` with only assignments after it,
/// `python` / `python3` / `python3.N` (any directory), then flag-only options
/// (`-u`, `-B`, …). Stops at the first word that is not such an option; an
/// option outside the flag-only set other than `-m` answers `None`.
fn python_head_end(words: &[String]) -> Option<usize> {
    let mut k = 0;
    while words.get(k).is_some_and(|w| is_assignment(w)) {
        k += 1;
    }
    if words.get(k).map(|w| normalized_command(w)).as_deref() == Some("env") {
        k += 1;
        while words.get(k).is_some_and(|w| is_assignment(w)) {
            k += 1;
        }
    }
    let head = normalized_command(words.get(k)?);
    let version = head.strip_prefix("python")?;
    let versioned = version.is_empty()
        || version == "3"
        || version
            .strip_prefix("3.")
            .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()));
    if !versioned {
        return None;
    }
    k += 1;
    while let Some(w) = words.get(k) {
        let Some(flags) = w.strip_prefix('-') else {
            break;
        };
        if flags == "m" {
            break;
        }
        if flags.is_empty() || !flags.chars().all(|c| "bBdEiIOPqsSuvR".contains(c)) {
            return None;
        }
        k += 1;
    }
    Some(k)
}

/// `src` with `#` comments removed and the contents of plain string literals
/// replaced by spaces (newlines kept; quotes and prefixes kept), followed by
/// the code of every f-string replacement field, one per line. `None` when
/// `src` does not tokenise: a string not closed (a one-quote string at its
/// newline, any string at the end of the text), a bracket closed that was
/// never opened, or a bracket left open.
fn code_view(src: &str) -> Option<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut fields = String::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '\'' || c == '"' {
            let prefix: String = out
                .chars()
                .rev()
                .take_while(|p| p.is_ascii_alphanumeric() || *p == '_')
                .collect();
            let fstring = prefix.len() <= 2 && prefix.chars().any(|p| p == 'f' || p == 'F');
            let triple = chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
            let q = if triple { 3 } else { 1 };
            out.extend(std::iter::repeat_n(c, q));
            i += q;
            let mut content = String::new();
            let mut closed = false;
            while i < chars.len() {
                let d = chars[i];
                if d == '\\' {
                    let e = *chars.get(i + 1)?;
                    content.push(d);
                    content.push(e);
                    out.push(' ');
                    out.push(if e == '\n' { '\n' } else { ' ' });
                    i += 2;
                    continue;
                }
                if d == '\n' && !triple {
                    return None;
                }
                if d == c
                    && (!triple || (chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c)))
                {
                    out.extend(std::iter::repeat_n(c, q));
                    i += q;
                    closed = true;
                    break;
                }
                content.push(d);
                out.push(if d == '\n' { '\n' } else { ' ' });
                i += 1;
            }
            if !closed {
                return None;
            }
            if fstring {
                for field in fstring_fields(&content) {
                    fields.push('\n');
                    fields.push_str(&field);
                }
            }
            continue;
        }
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    if depth != 0 {
        return None;
    }
    out.push_str(&fields);
    Some(out)
}

/// How many `=` in `text` follow a `>` (or `|`), blanks between allowed: the
/// `>=word` / `>>=word` / `> =word` / `>|=word` spellings of a shell redirect
/// to a zsh `=word` target, which are also Python's `>=` and `>>=` operators.
fn gt_equals_count(text: &str) -> usize {
    let mut n = 0;
    let mut prev = ' ';
    for c in text.chars() {
        if c == '=' && matches!(prev, '>' | '|') {
            n += 1;
        }
        if !c.is_whitespace() {
            prev = c;
        }
    }
    n
}

/// True ONLY when every `>=` / `>>=` in the Python program `src` (backlog
/// 19d77004, review R78B-1) is Python OPERATOR syntax outside any string
/// literal or comment, so the zsh `=word` redirect target it spells is never
/// text Python prints for a shell to run. Counted by comparing `src` with its
/// [`python_redirect_view`] (literals and comments blanked): a `>=` that
/// survives only in `src` sits inside a literal or comment. A program that does
/// not tokenise answers `false` (fail closed).
pub(in crate::detect) fn python_gt_equals_only_in_code(src: &str) -> bool {
    python_redirect_view(src, |_| false)
        .is_some_and(|view| gt_equals_count(src) == gt_equals_count(&view))
}

/// [`python_gt_equals_only_in_code`] for one interpreter payload of `all`. A
/// payload may be the whole argument tail (`"print(a>=1)" 2>&1`, the program
/// still in its shell quotes). It then qualifies when its FIRST shell word,
/// unquoted, is itself one of `all` (judged on its own) and carries every `>=`
/// the tail has. A word that is not one of `all` is never trusted: unquoting
/// can turn a literal into code (a quoted `echo 1 >=ls` inside `print(...)`
/// becomes bare code once the quotes are removed). Anything else answers
/// `false` (fail closed).
pub(in crate::detect) fn python_payload_gt_equals_is_operator(
    payload: &str,
    all: &[String],
) -> bool {
    python_gt_equals_only_in_code(payload)
        || super::super::first_shell_word(payload).is_some_and(|word| {
            all.contains(&word)
                && gt_equals_count(&word) == gt_equals_count(payload)
                && python_gt_equals_only_in_code(&word)
        })
}

/// `src` (a Python program) with the text of every string literal and `#`
/// comment, and the literal's quote delimiters, replaced by spaces, newlines
/// kept, prefixes and all code kept as is, EXCEPT a literal or comment for
/// whose text `keep` answers true: that text is kept, but with each `'`, `"`
/// and `\` in it replaced by a space. An f-string is a literal here too (its fields
/// are Python code, never shell). `None` when `src` does not tokenise
/// ([`code_view`]'s rule: an unclosed string, an unbalanced bracket), so the
/// caller keeps the raw body. Used only for the redirect view of a body that
/// `python3 -` runs ([`super::super::heredoc::python_stdin_redirect_view`]).
/// `src` is read, and the view returned, with Python's line terminators
/// ([`python_newlines`]: each CR / CRLF is a `\n` in the view).
pub(in crate::detect) fn python_redirect_view(
    src: &str,
    keep: impl Fn(&str) -> bool,
) -> Option<String> {
    python_redirect_view_with(src, keep, false)
}

/// [`python_redirect_view`]; with `keep_separators` the shell command
/// separators `;`, `&` and `|` of blanked text stay as they are (backlog
/// c5202092). A literal such as `"a && b"` is then cut into the same number of
/// shell segments in the view as in the raw text, which the segment view
/// ([`super::super::heredoc::python_stdin_segment_view`]) needs to stay
/// index-aligned. The kept characters are operators between blank segments.
pub(in crate::detect) fn python_redirect_view_with(
    src: &str,
    keep: impl Fn(&str) -> bool,
    keep_separators: bool,
) -> Option<String> {
    let src = &*python_newlines(src);
    code_view(src)?;
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    // A kept text loses its quote and backslash characters (each becomes a
    // space): they mean nothing to the shell here, and an apostrophe left in
    // (`# don't > \`x\``) would open a shell quote that swallows the lines
    // after the body, a real `> /etc/hosts` included.
    let blank = |text: &[char], out: &mut String| {
        let kept = keep(&text.iter().collect::<String>());
        out.extend(text.iter().map(|&c| match c {
            '\n' => '\n',
            '\'' | '"' | '\\' => ' ',
            c if kept => c,
            ';' | '&' | '|' if keep_separators => c,
            _ => ' ',
        }));
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '#' {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            blank(&chars[start..i], &mut out);
            continue;
        }
        if c != '\'' && c != '"' {
            out.push(c);
            i += 1;
            continue;
        }
        let triple = chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
        let q = if triple { 3 } else { 1 };
        out.extend(std::iter::repeat_n(' ', q));
        i += q;
        let start = i;
        loop {
            // `code_view` accepted `src`, so every literal closes.
            let d = *chars.get(i)?;
            if d == '\\' {
                i += 2;
                continue;
            }
            if d == c && (!triple || (chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c)))
            {
                break;
            }
            i += 1;
        }
        blank(&chars[start..i], &mut out);
        out.extend(std::iter::repeat_n(' ', q));
        i += q;
    }
    Some(out)
}

/// The replacement-field code of an f-string body: the text of each top-level
/// `{…}` (`{{` / `}}` are literal braces). A field left open runs to the end.
fn fstring_fields(content: &str) -> Vec<String> {
    let chars: Vec<char> = content.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1) == Some(&'{') {
            i += 2;
            continue;
        }
        if chars[i] != '{' {
            i += 1;
            continue;
        }
        let mut depth = 1usize;
        let mut field = String::new();
        i += 1;
        while i < chars.len() {
            match chars[i] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            field.push(chars[i]);
            i += 1;
        }
        out.push(field);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{code_view, fstring_fields};

    #[test]
    fn code_view_blanks_strings_and_comments_and_keeps_fstring_fields() {
        let v = code_view("s = 'a `x` b'  # c `y`\nt = f\"{os.system(c)}\"\n").unwrap();
        assert!(!v.contains('`'), "{v}");
        assert!(v.contains("os.system(c)"), "{v}");
        assert_eq!(
            fstring_fields("a {{b}} {c:>3} {d['k']}"),
            vec!["c:>3", "d['k']"]
        );
    }

    #[test]
    fn code_view_refuses_what_does_not_tokenise() {
        assert_eq!(code_view("s = 'abc\nx = 1\n"), None);
        assert_eq!(code_view("s = \"\"\"abc\n"), None);
        assert_eq!(code_view("f(x\n"), None);
        assert_eq!(code_view("x)\n"), None);
        assert!(code_view("\"\"\"\nmulti\nline\n\"\"\"\n").is_some());
    }

    #[test]
    fn child_process_stdin_reading_is_judged_by_the_child_started() {
        use super::child_process_may_read_stdin as reads;
        // A child that may run the inherited stdin as code, or one not read statically.
        for p in [
            "import os; os.system(\"python3 -m asyncio\")",
            "import os; os.system(\"bash\")",
            "import os; os.system('env sh')",
            "import os; os.system(\"$X\")",
            "import os; c=\"python3\"; os.system(c)",
            "import os; os.system(input())",
            "import os; os.system(f\"bash\")",
            "import os; os.system(\"ba\" + \"sh\")",
            "import subprocess; subprocess.run([\"ls\"])",
            "from os import system; system(\"bash\")",
            "import os as o; s = o.system; s(\"bash\")",
            "from os import *; system(\"ls\")",
            "import os; g(os)",
            "__import__(\"os\").system(\"ls\")",
            "import os; os.execv(\"/bin/ls\", [])",
            "import os; os.system(\"/bin/ba*\")",
            "import os; os.system(\"/bin/b?sh\")",
            "import os; os.system(\"{bash,}\")",
            "import os; os.system(\"/bin/[b]ash\")",
            "import os; os.system(\"~/bash\")",
            "import os; os.system(\"\\N{LATIN SMALL LETTER B}ash\")",
            "import os; os.system(r\"b\\ash\")",
            "import os; os.system(\". /dev/stdin\")",
            "import os; os.system(\"source /dev/stdin\")",
            "import os; os.system(\"X=1 . -\")",
            "import os; os.system(\"command . /tmp/x\")",
            "import os; os.system(\"'.' /tmp/x\")",
            "import os; os.system(\"eval x\")",
            "import os; os.system(\"cat /dev/fd/0\")",
            "import os; os.system(\"cat /proc/self/fd/0\")",
        ] {
            assert!(reads(p), "{p}");
        }
        // No child, or a literal child that does not read stdin as code.
        for p in [
            "import os",
            "import os, sys; print(len(sys.stdin.read()))",
            "import os; print(os.getcwd())",
            "import shutil; print(shutil.which(\"ls\"))",
            "import os; os.system(\"ls\")",
            "import os; os.system(\"grep chmod\")",
            "import os; os.system(\"ls .\")",
            "import os; os.system(\"find . -name x\")",
            "import os; os.remove(\"x\")",
        ] {
            assert!(!reads(p), "{p}");
        }
    }
}
