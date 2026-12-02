//! GNU `parallel` (and `sem`, which is `parallel --semaphore`), reduced to the
//! direct command lines it runs.
//!
//! `parallel [OPTIONS] CMD … ::: items` starts, for each input tuple, ONE job:
//! CMD with the tuple substituted for the replacement strings (or appended
//! when there are none). A tuple is one item of a single source, one
//! combination across several `:::` sources (`:::+` links them instead), the
//! columns `--colsep` splits an item into, or the `-N`/`-n`/`-L` items grouped
//! together (`-m`/`-X`: all of them). Without `-q` parallel joins the words the
//! outer shell left (quotes already removed) with spaces and a SUBSHELL reads
//! that text again, so `parallel echo 'x; rm -rf ~' ::: a` runs
//! `echo x; rm -rf ~ a`. This module builds those command lines — from the
//! unquoted word texts, or quoted again under `-q` — and hands each to
//! `detect_bash`, the judge of the direct form. `--wd DIR` makes each line
//! `cd DIR && LINE`; the files `--joblog` / `--results` / `--return` /
//! `--tmpdir` write are judged as write targets.
//!
//! The verdict of [`parallel_decision`] is the strictest of two readings: the
//! BASELINE (every non-option word before the first input marker, read as the
//! start of a command line, with no items — the judgment this repository made
//! before the reduction existed, which is a floor nothing may loosen) and the
//! reduction above. So a form the reduction cannot read and answers Ask for
//! still gets the Deny its visible command line earns.
//!
//! What cannot be reduced is Ask, never Allow: an option outside the arity
//! tables (the command word cannot be located), a replacement string the
//! tables do not know how to redefine (`--rpl`, `--er`, `--parens` ...), a
//! perl expression `{= =}`, `--header` other than `:` over literal sources
//! (named columns are mapped to `{N}`), a `--colsep` regexp the `regex` crate
//! cannot read the way perl does (no compile, capture groups, empty match),
//! grouping combined with several sources or `--colsep`, sources mixing files
//! with literal items, a replacement string (also `{rpl:format}`) as the
//! program, the `--plus` strings standing for an unresolved expansion, an
//! option value that may or may not be the command, and — for a shell, an
//! interpreter, `eval`, `--pipe` or a replacement string in command position
//! (also behind a wrapper such as `nice`) — input items from a file, a `<`
//! redirect or an expansion (the items are executed as code). Input arriving
//! on a PIPE is judged by [`piped_code`] at the call site that sees the
//! pipeline.
//!
//! Tables are data; the control flow below only reads them.

use super::super::{
    command_candidates, depth_exhausted, detect_bash, faithful_tail, is_code_interpreter, is_shell,
    normalized_command, Ctx, Decision, VerdictAcc, MAX_SHELL_DEPTH,
};
use super::{judge, set_payload_from, FindXargsFacts};
use crate::facts::git_stage::{shell_argv, ArgvWord};

/// Input-source markers: everything from the first one on is DATA for the
/// command. `::::` / `::::+` read the items from FILES; a `+` ending links
/// the source to the previous one instead of combining them.
const INPUT_MARKERS: &[&str] = &[":::", "::::", ":::+", "::::+"];
const FILE_MARKERS: &[&str] = &["::::", "::::+"];
/// More tuples than this are not enumerated (Ask).
const MAX_TUPLES: usize = 256;

/// Option arity. A value-taking option's value is not the command word; an
/// OPTIONAL-value option's next word may be its value or the command (cannot
/// be told: Ask); an option in no table leaves the command position
/// undetermined (Ask).
const VALUE_SHORT: &str = "jPSaNndELCIs";
const OPTIONAL_SHORT: &str = "le";
const FLAG_SHORT: &str = "kmXxuvqt0prMohVgT";
const VALUE_LONG: &[&str] = &[
    "jobs",
    "max-procs",
    "sshlogin",
    "sshloginfile",
    "slf",
    "arg-file",
    "colsep",
    "col-sep",
    "delimiter",
    "max-args",
    "max-replace-args",
    "tmpdir",
    "tempdir",
    "joblog",
    "results",
    "res",
    "retries",
    "timeout",
    "workdir",
    "wd",
    "trim",
    "halt",
    "delay",
    "load",
    "memfree",
    "basefile",
    "bf",
    "transferfile",
    "tf",
    "return",
    "env",
    "nice",
    "recstart",
    "recend",
    "block",
    "block-size",
    "argsep",
    "arg-sep",
    "sshdelay",
    "tagstring",
    "ctagstring",
    "max-chars",
    "halt-on-error",
    "group-by",
    "header",
    "id",
    "semaphorename",
    // The rest of the GNU parallel manual's OPTIONS list that takes a value
    // (https://www.gnu.org/software/parallel/parallel.html, read 2026-12-02);
    // the options the manual lists that are NOT in any table (`--arg-file-sep`,
    // `--profile`, `--tmux`, `--shebang`, `--sql*`, `--ssh`, `--template`,
    // `--record-env`, `--_parset` ...) change which words are items, read
    // option files or write outside the working tree, so they stay Ask.
    "bin",
    "block-timeout",
    "bt",
    "combineexec",
    "combine-executable",
    "compress-program",
    "decompress-program",
    "filter",
    "jl",
    "limit",
    "match",
    "memsuspend",
    "milestone",
    "minversion",
    "process-slot-var",
    "shard",
    "shell-completion",
    "rsync-opts",
    "semaphore-name",
    "semaphore-timeout",
    "st",
    "ssh-delay",
    "trc",
    "term-seq",
    "termseq",
    "combine-exec",
    "total-jobs",
    "total",
];
const OPTIONAL_LONG: &[&str] = &["max-lines", "eof"];
const FLAG_LONG: &[&str] = &[
    "group",
    "ungroup",
    "keep-order",
    "null",
    "xargs",
    "pipe",
    "pipepart",
    "round-robin",
    "tag",
    "link",
    "linebuffer",
    "line-buffer",
    "verbose",
    "bar",
    "eta",
    "progress",
    "dry-run",
    "dryrun",
    "quote",
    "files",
    "semaphore",
    "no-notice",
    "will-cite",
    "silent",
    "interactive",
    "cleanup",
    "transfer",
    "nonall",
    "version",
    "help",
    "citation",
    "fg",
    "bg",
    "wait",
    "no-run-if-empty",
    "lb",
    "shuf",
    "color",
    "color-failed",
    "ctag",
    "tty",
    "compress",
    "csv",
    "resume",
    "resume-failed",
    "retry-failed",
    "number-of-cores",
    "number-of-cpus",
    "number-of-sockets",
    "number-of-threads",
    "use-cores-instead-of-threads",
    "use-sockets-instead-of-threads",
    "no-keep-order",
    "max-line-length-allowed",
    "plus",
    // The manual's flags (no value). `--shell-quote`, `--embed`, `--bibtex`,
    // `--show-limits` ... only print; none of them runs anything.
    "bibtex",
    "cat",
    "cf",
    "fast",
    "fifo",
    "filter-hosts",
    "gnu",
    "hostgroups",
    "hgrp",
    "ll",
    "latest-line",
    "xapply",
    "controlmaster",
    "onall",
    "open-tty",
    "output-as-files",
    "outputasfiles",
    "files0",
    "spreadstdin",
    "pipe-part",
    "plain",
    "embed",
    "noswap",
    "regexp",
    "remove-rec-sep",
    "removerecsep",
    "rrs",
    "round",
    "session",
    "shell-quote",
    "shellquote",
    "show-limits",
    "skip-first-line",
    "tee",
    "unsafe",
    "use-cpus-instead-of-cores",
    "exit",
];
/// Flags after which parallel only prints and exits: no job is ever started,
/// whatever follows them.
const NO_EXEC_LONG: &[&str] = &[
    "shell-quote",
    "shellquote",
    "embed",
    "bibtex",
    "citation",
    "version",
    "help",
    "show-limits",
    "number-of-cores",
    "number-of-cpus",
    "number-of-sockets",
    "number-of-threads",
];
/// Options that redefine replacement strings (`-I STR`, `-i[STR]`,
/// `--replace[=STR]` and `--plus` are modelled, the rest is not): the default
/// substitution no longer describes the command line.
const REPLACE_LONG: &[&str] = &[
    "rpl",
    "extensionreplace",
    "er",
    "parens",
    "basenamereplace",
    "bnr",
    "dirnamereplace",
    "dnr",
    "basenameextensionreplace",
    "bner",
];
/// Options whose value is a file parallel WRITES (judged as a write target).
const OUTPUT_LONG: &[&str] = &[
    "joblog",
    "jl",
    "results",
    "res",
    "tmpdir",
    "tempdir",
    "return",
    "trc",
    "combineexec",
    "combine-exec",
    "combine-executable",
];
/// Options whose value is a perl expression parallel EVALUATES.
const PERL_LONG: &[&str] = &["filter", "group-by", "bin", "shard"];
/// Options whose value is a shell command parallel RUNS (once per job).
const SHELL_LONG: &[&str] = &["limit"];
/// Options whose value is a program parallel RUNS on the job output.
const PROGRAM_LONG: &[&str] = &["compress-program", "decompress-program"];
/// Compressors `--compress-program` may name without it being a command to
/// worry about.
const COMPRESSORS: &[&str] = &[
    "gzip", "pigz", "bzip2", "pbzip2", "lbzip2", "xz", "pixz", "lzma", "lzop", "lz4", "zstd",
    "pzstd", "plzip", "lzip",
];
/// Options naming an extra replacement string for the job sequence number or
/// the job slot: it is replaced by a number.
const NUMERIC_LONG: &[&str] = &["seqreplace", "slotreplace"];

/// What an option's value is executed as.
#[derive(Clone, Copy)]
enum Exec {
    Perl,
    Shell,
    Program,
}
/// Options naming the separator that starts the items (replacing `:::`).
const SEPARATOR_LONG: &[&str] = &["argsep", "arg-sep"];
/// Options naming the directory every job runs in.
const WORKDIR_LONG: &[&str] = &["workdir", "wd"];
/// `--pipe`-like options: the items are handed to the command's STDIN.
const PIPE_LONG: &[&str] = &["pipe", "pipepart"];

/// How items are put together into one job.
#[derive(Clone, Copy)]
enum Group {
    /// `-N n` / `-n n` / `-L n` / `--max-args n`: n items per job.
    Count(usize),
    /// `-m` / `-X` / `--xargs`: as many items as fit — all of them.
    All,
}

/// What the words before the items say.
#[derive(Default)]
struct Head {
    /// Index of the command word.
    command_start: Option<usize>,
    /// Index of the first input marker (at or after the command).
    items_start: Option<usize>,
    /// The items come from an `-a` / `--arg-file`.
    file_fed: bool,
    /// An option outside the tables, or an optional-value option standing
    /// before another word: the command position is undetermined.
    unknown_option: bool,
    /// A replacement-string option that is not modelled.
    custom_replace: bool,
    /// `-I STR`: STR is the replacement string instead of `{}`.
    replace_str: Option<String>,
    /// `--plus`: the extended replacement strings (`{%.txt}`, `{/str}` …).
    plus: bool,
    /// Option values parallel executes, and what as.
    exec: Vec<(Exec, (usize, bool))>,
    /// `--seqreplace STR` / `--slotreplace STR`: strings replaced by a number.
    numeric: Vec<String>,
    /// `--shell-quote` / `--version` ...: parallel prints and exits.
    no_exec: bool,
    /// `--retry-failed`: the commands come back from the `--joblog` file.
    retry_failed: bool,
    /// `--csv`: the items are CSV records (quoting included).
    csv: bool,
    /// `--header REGEXP`: the first item of each source names its column.
    header: Option<String>,
    /// Items per job.
    group: Option<Group>,
    /// A grouping option whose count is not a positive number.
    group_bad: bool,
    /// `--colsep SEP`: an item splits into columns at SEP.
    colsep: Option<String>,
    /// `--pipe` / `--pipepart`.
    pipe: bool,
    /// `-q` / `--quote`: the command words stay quoted.
    quote: bool,
    /// The separator given by `--arg-sep` (it replaces `:::`).
    sep: Option<String>,
    /// Words that hold a written file's name: (word index, value attached
    /// after `=`).
    outputs: Vec<(usize, bool)>,
    /// The word holding the `--wd` value (same encoding).
    workdir: Option<(usize, bool)>,
}

/// Which replacement strings are in force: `-I STR` / `-i STR` / `--replace=STR`
/// replace `{}` by STR (the positional `{N}` stay), `--plus` adds the extended
/// strings.
#[derive(Clone, Copy)]
struct Rpl<'a> {
    custom: Option<&'a str>,
    plus: bool,
    /// Strings that stand for a job number (`--seqreplace`, `--slotreplace`).
    numeric: &'a [String],
}

impl Head {
    fn rpl(&self) -> Rpl<'_> {
        Rpl {
            custom: self.replace_str.as_deref(),
            plus: self.plus,
            numeric: &self.numeric,
        }
    }

    fn set_count(&mut self, value: Option<&str>) {
        match value
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0)
        {
            Some(n) => self.group = Some(Group::Count(n)),
            None => self.group_bad = true,
        }
    }
}

/// An input marker. After `--arg-sep SEP`, SEP replaces `:::` (file markers
/// stay).
fn is_marker(t: &str, sep: &Option<String>) -> bool {
    match sep {
        Some(s) => s == t || FILE_MARKERS.contains(&t),
        None => INPUT_MARKERS.contains(&t),
    }
}

fn scan_options(words: &[&str], head: &mut Head) {
    let mut i = 0;
    while i < words.len() {
        let t = words[i];
        if is_marker(t, &head.sep) {
            head.items_start = Some(i);
            return;
        }
        if t == "--" {
            match words.get(i + 1) {
                Some(next) if !is_marker(next, &head.sep) => head.command_start = Some(i + 1),
                Some(_) => head.items_start = Some(i + 1),
                None => {}
            }
            return;
        }
        if t.is_empty() || !t.starts_with('-') || t == "-" {
            head.command_start = Some(i);
            return;
        }
        if let Some(long) = t.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            if REPLACE_LONG.contains(&name) {
                head.custom_replace = true;
                return;
            }
            if NUMERIC_LONG.contains(&name) {
                // `--seqreplace STR`: STR stands for a number.
                match value.or_else(|| words.get(i + 1).copied()) {
                    Some(v) if !v.is_empty() => head.numeric.push(v.to_string()),
                    _ => {
                        head.unknown_option = true;
                        return;
                    }
                }
                i += if value.is_some() { 1 } else { 2 };
                continue;
            }
            if name == "replace" {
                // `--replace[=STR]`: STR only attached; bare it is `{}`.
                if let Some(v) = value.filter(|v| !v.is_empty()) {
                    head.replace_str = Some(v.to_string());
                }
                i += 1;
                continue;
            }
            head.plus |= name == "plus";
            head.no_exec |= NO_EXEC_LONG.contains(&name);
            head.retry_failed |= name == "retry-failed";
            head.csv |= name == "csv";
            head.pipe |= PIPE_LONG.contains(&name);
            if name == "xargs" {
                head.group = Some(Group::All);
            }
            if OPTIONAL_LONG.contains(&name) {
                if value.is_none() && i + 1 < words.len() {
                    head.unknown_option = true;
                    return;
                }
                if name == "max-lines" {
                    head.set_count(value.or(Some("1")));
                }
                i += 1;
            } else if VALUE_LONG.contains(&name) {
                let given = value.or_else(|| words.get(i + 1).copied());
                match name {
                    "arg-file" if given.is_some() => head.file_fed = true,
                    "max-args" | "max-replace-args" => head.set_count(given),
                    "colsep" | "col-sep" => head.colsep = given.map(str::to_string),
                    "header" => head.header = given.map(str::to_string),
                    _ if SEPARATOR_LONG.contains(&name) => match given {
                        Some(v) => head.sep = Some(v.to_string()),
                        None => {
                            head.unknown_option = true;
                            return;
                        }
                    },
                    _ => {}
                }
                let at = if value.is_some() {
                    (i, true)
                } else {
                    (i + 1, false)
                };
                if OUTPUT_LONG.contains(&name) {
                    head.outputs.push(at);
                }
                if PERL_LONG.contains(&name) {
                    head.exec.push((Exec::Perl, at));
                } else if SHELL_LONG.contains(&name) {
                    head.exec.push((Exec::Shell, at));
                } else if PROGRAM_LONG.contains(&name) {
                    head.exec.push((Exec::Program, at));
                }
                if WORKDIR_LONG.contains(&name) {
                    head.workdir = Some(at);
                }
                i += if value.is_some() { 1 } else { 2 };
            } else if FLAG_LONG.contains(&name) {
                head.quote |= name == "quote";
                i += 1;
            } else {
                head.unknown_option = true;
                return;
            }
            continue;
        }
        let mut consumed = 1;
        for (at, c) in t[1..].char_indices() {
            let attached = &t[1 + at + c.len_utf8()..];
            let given = if attached.is_empty() {
                words.get(i + 1).copied()
            } else {
                Some(attached)
            };
            if c == 'i' {
                // `-i[STR]`: STR only attached; bare it is `{}`.
                if !attached.is_empty() {
                    head.replace_str = Some(attached.to_string());
                }
                break;
            }
            head.quote |= c == 'q';
            head.no_exec |= c == 'h' || c == 'V';
            if c == 'm' || c == 'X' {
                head.group = Some(Group::All);
            }
            if VALUE_SHORT.contains(c) {
                match c {
                    'a' if given.is_some() => head.file_fed = true,
                    'N' | 'n' | 'L' => head.set_count(given),
                    'C' => head.colsep = given.map(str::to_string),
                    'I' => match given {
                        Some(v) if !v.is_empty() => head.replace_str = Some(v.to_string()),
                        _ => {
                            head.unknown_option = true;
                            return;
                        }
                    },
                    _ => {}
                }
                if attached.is_empty() {
                    consumed = 2;
                }
                break;
            }
            if OPTIONAL_SHORT.contains(c) {
                // Attached text is the value; standalone, the next word is
                // either the value or the command.
                if attached.is_empty() && i + 1 < words.len() {
                    head.unknown_option = true;
                    return;
                }
                if c == 'l' {
                    head.set_count(Some(if attached.is_empty() { "1" } else { attached }));
                }
                break;
            }
            if !FLAG_SHORT.contains(c) {
                head.unknown_option = true;
                return;
            }
        }
        i += consumed;
    }
}

fn head_of(words: &[&str]) -> Head {
    let mut head = Head::default();
    scan_options(words, &mut head);
    if head.items_start.is_none() {
        if let Some(c) = head.command_start {
            head.items_start = (c..words.len()).find(|&j| is_marker(words[j], &head.sep));
        }
    }
    head
}

/// The remover (`rm`/`unlink`) behind any wrapper in a command line.
fn remover_in(command: &[&str]) -> Option<String> {
    command_candidates(command)
        .into_iter()
        .map(|j| normalized_command(command[j]))
        .find(|w| matches!(w.as_str(), "rm" | "unlink"))
}

/// `parallel` among a pipeline stage's tokens runs a remover on items that come
/// from the pipe (no marker, no arg file): the remover, for the xargs feed rules.
pub(super) fn piped_remover(tokens: &[&str]) -> Option<String> {
    let head = head_of(tokens);
    if head.items_start.is_some() || head.file_fed {
        return None;
    }
    let start = head.command_start?;
    remover_in(&tokens[start..])
}

/// Whether the words that may be the program run what they are given as code:
/// a shell, an interpreter, `eval`, or a replacement string (the item IS the
/// command).
fn runs_input_as_code(command: &[&str], rpl: Rpl<'_>) -> bool {
    command_candidates(command).into_iter().any(|j| {
        let c = normalized_command(command[j]);
        is_shell(&c) || is_code_interpreter(&c) || c == "eval" || has_placeholder(command[j], rpl)
    }) || command.first().is_some_and(|w| has_placeholder(w, rpl))
}

/// `parallel` among a pipeline stage's tokens whose stdin is a PIPE: true when
/// what arrives would be executed as code (no command at all, a shell, an
/// interpreter, `eval`, `--pipe`, or a replacement string in command
/// position). The pipeline itself is the caller's to see.
pub(super) fn piped_code(tokens: &[&str]) -> bool {
    let head = head_of(tokens);
    if head.items_start.is_some() || head.file_fed || head.unknown_option || head.custom_replace {
        return false;
    }
    match head.command_start {
        None => true,
        Some(start) => {
            // Named columns (`--header`) come from the piped data itself.
            (head.header.is_some() && tokens[start].trim_start().starts_with('{'))
                || runs_input_as_code(&tokens[start..], head.rpl())
        }
    }
}

/// [`piped_code`]'s narrower case: each piped item IS the command line parallel
/// runs (no command at all, or a replacement string in command position). The
/// program text then arrives only on stdin, which is a Deny (user ruling
/// 2026-12-02); a shell / interpreter / `eval` command whose items are mere
/// arguments stays an Ask.
pub(super) fn piped_items_are_programs(tokens: &[&str]) -> bool {
    let head = head_of(tokens);
    if head.file_fed || head.unknown_option || head.custom_replace {
        return false;
    }
    let rpl = head.rpl();
    match head.command_start {
        None => head.items_start.is_none(),
        Some(start) => {
            (head.items_start.is_none()
                && tokens
                    .get(start)
                    .is_some_and(|w| has_placeholder(w, rpl)))
                // `parallel sh -c` / `parallel bash -c {}` / `parallel node -e`: the
                // item is the inline program, as in `xargs sh -c`
                // (`items_become_program`). A placeholder inside a fixed multi-word
                // program (`sh -c 'echo {}'`) is not claimed here.
                || super::items_become_program(&tokens[start..], &|t| {
                    has_placeholder(t, rpl)
                        && !t
                            .trim_matches(['\'', '"'])
                            .chars()
                            .any(char::is_whitespace)
                })
        }
    }
}

/// The form of an extended (`--plus`) replacement string: its value is
/// derived from the item in a way blastguard does not compute.
const OPAQUE: &str = "?";

/// What an [`OPAQUE`] value stands for in the command line the judge reads: an
/// expansion nobody can resolve.
const OPAQUE_VALUE: &str = "\"$PARALLEL_PLUS_VALUE\"";

/// Names of the `--plus` replacement strings that carry no item text.
const PLUS_NAMES: &[&str] = &["slot", "seq", "host", "sshlogin", "hgrp", "uniq"];

/// A replacement string of parallel's default table at `s[0] == '{'`: `{}`
/// `{.}` `{/}` `{//}` `{/.}` `{#}` `{%}`, and `{N}` / `{N.}` / `{N/}` /
/// `{N//}` / `{N/.}` for the Nth item of a tuple, each optionally followed by
/// `:FORMAT` (`{:%s}`, `{1:%s}`). With `--plus` the extended strings (`{%.txt}`,
/// `{/str}`, `{^str}` ...) count too, as [`OPAQUE`]. Returns its length, the
/// column and the form (`""`, `.`, `/`, `//`, `/.`, `#`, `%`, [`OPAQUE`]).
fn placeholder_at(s: &str, plus: bool) -> Option<(usize, Option<i64>, &str)> {
    let close = s.find('}')?;
    let whole = &s[1..close];
    let inner = whole.split_once(':').map_or(whole, |(before, _)| before);
    if inner == "#" || inner == "%" {
        return Some((close + 1, None, inner));
    }
    // `{-1}` counts columns from the end.
    let negative = inner.starts_with('-');
    let body = inner.strip_prefix('-').unwrap_or(inner);
    let digits = body.chars().take_while(char::is_ascii_digit).count();
    let form = &body[digits..];
    let col = if digits == 0 {
        None
    } else {
        body[..digits]
            .parse::<i64>()
            .ok()
            .map(|n| if negative { -n } else { n })
    };
    if matches!(
        form,
        "" | "." | ".." | "..." | "/" | "//" | "/." | "/.." | "/..."
    ) && (!negative || col.is_some())
    {
        // A format other than `%s` (`%.8s` cuts, `%q` quotes ...) changes the
        // text in a way blastguard does not compute.
        let reshaped = whole.split_once(':').is_some_and(|(_, f)| f != "%s");
        return Some((close + 1, col, if reshaped { OPAQUE } else { form }));
    }
    // `--match REGEXP`: `{n.m}` is the m-th group of the regexp on the n-th item.
    if digits > 0
        && form.len() > 1
        && form.starts_with('.')
        && form[1..].chars().all(|c| c.is_ascii_digit())
    {
        return Some((close + 1, col, OPAQUE));
    }
    let extended = form.starts_with(['%', '#', '/', '^', ',', '+'])
        || PLUS_NAMES.contains(&form)
        || form.starts_with("choose_");
    (plus && extended).then_some((close + 1, col, OPAQUE))
}

/// Whether a replacement string with this column and form is replaced under
/// `rpl`: with `-I STR` the bare `{}` is not (STR is), everything else is.
fn replaces(rpl: Rpl<'_>, col: Option<i64>, form: &str) -> bool {
    rpl.custom.is_none() || col.is_some() || !form.is_empty()
}

/// `text` holds a replacement string: `-I`'s STR, or one of the table's.
fn has_placeholder(text: &str, rpl: Rpl<'_>) -> bool {
    rpl.custom
        .is_some_and(|s| !s.is_empty() && text.contains(s))
        || text.char_indices().any(|(i, c)| {
            c == '{'
                && placeholder_at(&text[i..], rpl.plus)
                    .is_some_and(|(_, col, form)| replaces(rpl, col, form))
        })
}

/// The text of `form` applied to the item `text` (`{.}` drops the extension,
/// `{/}` the directory, `{//}` keeps only the directory).
fn derived(form: &str, text: &str) -> String {
    let strip_ext = |s: &str| match s.rfind('.') {
        Some(dot) if dot > 0 && !s[dot..].contains('/') => s[..dot].to_string(),
        _ => s.to_string(),
    };
    let strip_n = |s: &str, n: usize| (0..n).fold(s.to_string(), |acc, _| strip_ext(&acc));
    let base = text.rsplit('/').next().unwrap_or(text);
    match form {
        "." => strip_ext(text),
        ".." => strip_n(text, 2),
        "..." => strip_n(text, 3),
        "/" => base.to_string(),
        "/.." => strip_n(base, 2),
        "/..." => strip_n(base, 3),
        "//" => match text.rsplit_once('/') {
            Some(("", _)) => "/".to_string(),
            Some((d, _)) => d.to_string(),
            None => ".".to_string(),
        },
        "/." => strip_ext(base),
        "#" | "%" => "1".to_string(),
        _ => text.to_string(),
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `item` as it stands in the command line: a glob or an expansion stays as
/// written (the judge reads it as the direct form), anything else is the
/// quoted word parallel passes on. In command position the item IS the command
/// line, so it is not quoted.
fn item_value(form: &str, item: &ArgvWord, command_position: bool) -> String {
    if form == OPAQUE {
        return OPAQUE_VALUE.to_string();
    }
    if item.glob || !item.determined {
        return item.raw.clone();
    }
    let text = if form.is_empty() {
        item.text.clone()
    } else {
        derived(form, &item.text)
    };
    if command_position {
        text
    } else {
        shell_quote(&text)
    }
}

/// `word` (unquoted text) with the replacement strings filled in for `tuple`:
/// `{}` (or `-I`'s STR) is every item of the tuple, `{N}` the Nth.
fn expand(word: &str, tuple: &[ArgvWord], command_position: bool, rpl: Rpl<'_>) -> String {
    let joined = |form: &str| {
        if form == OPAQUE && tuple.is_empty() {
            return OPAQUE_VALUE.to_string();
        }
        tuple
            .iter()
            .map(|it| item_value(form, it, command_position))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut out = String::new();
    let mut rest = word;
    while let Some(c) = rest.chars().next() {
        if let Some(s) = rpl.custom.filter(|s| !s.is_empty() && rest.starts_with(*s)) {
            out.push_str(&joined(""));
            rest = &rest[s.len()..];
            continue;
        }
        if let Some(s) = rpl
            .numeric
            .iter()
            .find(|s| !s.is_empty() && rest.starts_with(s.as_str()))
        {
            out.push('1');
            rest = &rest[s.len()..];
            continue;
        }
        if c == '{' {
            if let Some((len, col, form)) = placeholder_at(rest, rpl.plus) {
                if replaces(rpl, col, form) {
                    let value = match col {
                        None => joined(form),
                        Some(n) => {
                            // `{N}` is the Nth column, `{-N}` the Nth from the end.
                            let at = if n > 0 {
                                usize::try_from(n - 1).ok()
                            } else {
                                usize::try_from(-n)
                                    .ok()
                                    .and_then(|m| tuple.len().checked_sub(m))
                                    .filter(|_| n < 0)
                            };
                            at.and_then(|k| tuple.get(k))
                                .map(|it| item_value(form, it, command_position))
                                .unwrap_or_default()
                        }
                    };
                    out.push_str(&value);
                    rest = &rest[len..];
                    continue;
                }
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// `--colsep` is a Perl regexp. Only what the `regex` crate reads the same
/// way is split: it must compile, have no capture groups (Perl keeps them as
/// columns) and never match the empty string.
fn colsep_regex(sep: &str) -> Option<regex::Regex> {
    match regex::Regex::new(sep) {
        Ok(re) if re.captures_len() == 1 && !re.is_match("") => Some(re),
        _ => None,
    }
}

/// The contents of the quoted string literals in a perl expression: text a
/// program such as `system("rm -rf ~")` would hand to a shell.
fn perl_literals(expr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<(char, String)> = None;
    for c in expr.chars() {
        match (&mut open, c) {
            (None, '"' | '\'') => open = Some((c, String::new())),
            (Some((q, buf)), _) if c == *q => {
                out.push(std::mem::take(buf));
                open = None;
            }
            (Some((_, buf)), _) => buf.push(c),
            _ => {}
        }
    }
    out
}

/// The tokenizer expands a leading `~` with the process's HOME before this
/// module sees the word. A directory that is (under) that HOME is written as
/// `~` again, so the judge resolves it against the home the SCOPE knows (the
/// same directory wherever the two agree).
fn tilde_again(dir: &str) -> String {
    let Ok(home) = std::env::var("HOME") else {
        return dir.to_string();
    };
    let home = home.trim_end_matches('/');
    if home.is_empty() || !home.starts_with('/') {
        return dir.to_string();
    }
    match dir.strip_prefix(home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => dir.to_string(),
    }
}

/// `word` with the `--header` column names (`{a}`, `{a.}`, `{a/}` ...) written
/// as the positional `{N}` of the source they head.
fn name_to_column(word: &str, names: &[String]) -> String {
    if names.is_empty() || !word.contains('{') {
        return word.to_string();
    }
    let mut out = String::new();
    let mut rest = word;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find('}') else { break };
        let whole = &rest[1..close];
        let (inner, format) = match whole.split_once(':') {
            Some((a, b)) => (a, Some(b)),
            None => (whole, None),
        };
        let hit = names.iter().enumerate().find_map(|(k, n)| {
            let form = inner.strip_prefix(n.as_str())?;
            matches!(form, "" | "." | "/" | "//" | "/.").then_some((k, form))
        });
        match hit {
            Some((k, form)) => {
                out.push_str(&format!("{{{}{form}", k + 1));
                if let Some(f) = format {
                    out.push(':');
                    out.push_str(f);
                }
                out.push('}');
            }
            None => out.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// One input source: from a file (`::::`), linked to the previous one
/// (`:::+`), and its items.
struct Source<'a> {
    file: bool,
    linked: bool,
    items: Vec<&'a ArgvWord>,
}

/// Every tuple the literal sources make: linked sources are zipped (the
/// shorter wraps around), the groups are combined, one item from each.
fn tuples_of(sources: &[&Source<'_>]) -> Vec<Vec<ArgvWord>> {
    let mut groups: Vec<Vec<Vec<ArgvWord>>> = Vec::new();
    for src in sources {
        if let (true, Some(rows)) = (src.linked, groups.last_mut()) {
            let n = rows.len().max(src.items.len());
            let prev = rows.clone();
            *rows = (0..n)
                .map(|k| {
                    let mut row = prev[k % prev.len()].clone();
                    row.push(src.items[k % src.items.len()].clone());
                    row
                })
                .collect();
        } else {
            groups.push(src.items.iter().map(|it| vec![(*it).clone()]).collect());
        }
    }
    let mut tuples: Vec<Vec<ArgvWord>> = vec![Vec::new()];
    for rows in &groups {
        let mut next = Vec::new();
        for t in &tuples {
            for r in rows {
                let mut t2 = t.clone();
                t2.extend(r.iter().cloned());
                next.push(t2);
            }
        }
        tuples = next;
    }
    tuples
}

/// `item` split at `sep` into column words (an item that is not plain text
/// stays one column).
fn columns(item: &ArgvWord, sep: &regex::Regex) -> Vec<ArgvWord> {
    if item.glob || !item.determined {
        return vec![item.clone()];
    }
    sep.split(&item.text)
        .map(|c| ArgvWord {
            raw: shell_quote(c),
            text: c.to_string(),
            determined: true,
            glob: false,
        })
        .collect()
}

/// Record an Ask and finish: the strictest of it and what was seen so far.
fn ask(mut acc: VerdictAcc, why: &str) -> Decision {
    match acc.record(Decision::ask(why.to_string())) {
        Some(d) => d,
        None => acc.finish(),
    }
}

/// The values `raw` takes over `tuples` when it holds a replacement string,
/// else itself.
fn per_tuple(raw: &str, tuples: &[Vec<ArgvWord>], rpl: Rpl<'_>) -> Vec<String> {
    if tuples.is_empty() || !has_placeholder(raw, rpl) {
        vec![raw.to_string()]
    } else {
        tuples.iter().map(|t| expand(raw, t, false, rpl)).collect()
    }
}

/// The strictest verdict over the command lines `parallel` runs for `text`
/// (the words after `parallel`, as written).
fn reduce(text: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    let mut acc = VerdictAcc::default();
    let Ok(argv) = shell_argv(text) else {
        return ask(
            acc,
            "blastguard cannot split the `parallel` command line into words, so it cannot read \
what it runs",
        );
    };
    let words = &argv.words;
    let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let head = head_of(&texts);
    let options_end = head
        .command_start
        .or(head.items_start)
        .unwrap_or(words.len());
    let replace = head.rpl();
    if head.unknown_option
        || head.custom_replace
        || head.group_bad
        || words[..options_end].iter().any(|w| !w.determined)
    {
        return ask(
            acc,
            "`parallel` has an option blastguard does not model (or one it cannot read), so it \
cannot tell which command lines the items are substituted into",
        );
    }
    let end = head.items_start.unwrap_or(words.len());
    if texts[..end].iter().any(|t| t.contains("{=")) {
        // Not evaluated, but a program text it quotes is judged like a command.
        for t in texts[..end].iter().filter(|t| t.contains("{=")) {
            for lit in perl_literals(t) {
                if let Some(d) = acc.record(detect_bash(&lit, depth + 1, ctx)) {
                    return d;
                }
            }
        }
        return ask(
            acc,
            "`parallel` has a perl replacement expression `{= … =}`, which blastguard cannot read",
        );
    }

    if head.no_exec {
        // `--shell-quote`, `--version` ...: parallel prints and exits, whatever
        // else is on the line.
        return acc.finish();
    }
    if head.retry_failed {
        return ask(
            acc,
            "`parallel --retry-failed` runs the command lines read back from its `--joblog` file, \
which blastguard cannot read",
        );
    }

    // Input sources: one tuple per combination.
    let mut sources: Vec<Source> = Vec::new();
    if let Some(start) = head.items_start {
        for w in &words[start..] {
            if is_marker(&w.text, &head.sep) {
                sources.push(Source {
                    file: FILE_MARKERS.contains(&w.text.as_str()),
                    linked: w.text.ends_with('+'),
                    items: Vec::new(),
                });
            } else if let Some(last) = sources.last_mut() {
                last.items.push(w);
            }
        }
    }
    let any_file = sources.iter().any(|s| s.file);
    let file_fed = head.file_fed || argv.stdin_redirect || any_file;
    // `--header :`: the first item of each literal source names its column.
    let mut names: Vec<String> = Vec::new();
    if let Some(h) = &head.header {
        let named_ok = h == ":"
            && !file_fed
            && (head.colsep.is_none() || sources.len() == 1)
            && !sources.is_empty()
            && sources
                .iter()
                .all(|s| s.items.first().is_some_and(|w| w.determined && !w.glob))
            && head
                .colsep
                .as_deref()
                .is_none_or(|c| colsep_regex(c).is_some());
        if !named_ok {
            return ask(
                acc,
                "`parallel --header` names the columns from data blastguard cannot read, so it \
cannot tell which command lines the items are substituted into",
            );
        }
        let sep = head.colsep.as_deref().and_then(colsep_regex);
        for s in &mut sources {
            let first = s.items.remove(0);
            match &sep {
                // The header record splits into column names like any record.
                Some(re) => names.extend(re.split(&first.text).map(str::to_string)),
                None => names.push(first.text.clone()),
            }
        }
    }
    // `--csv`: records with CSV quoting. Only quote-free items split like a
    // plain `--colsep` (default `,`); a quote, or a header record, is Ask.
    let colsep: Option<String> = if head.csv {
        let quoted = sources.iter().any(|s| {
            s.items
                .iter()
                .any(|w| w.text.contains('"') || !w.determined)
        });
        if quoted || head.header.is_some() {
            return ask(
                acc,
                "`parallel --csv` reads quoted CSV records, which blastguard cannot split the way \
parallel does",
            );
        }
        head.colsep.clone().or_else(|| Some(",".to_string()))
    } else {
        head.colsep.clone()
    };
    let named: Vec<String> = texts.iter().map(|t| name_to_column(t, &names)).collect();
    let texts: Vec<&str> = named.iter().map(String::as_str).collect();
    let literal: Vec<&Source> = sources.iter().filter(|s| !s.file).collect();
    let items_unknown = literal
        .iter()
        .any(|s| s.items.iter().any(|w| !w.determined));
    let unknown_input = file_fed || items_unknown;
    let size = literal
        .iter()
        .filter(|s| !s.linked)
        .try_fold(1usize, |n, s| n.checked_mul(s.items.len().max(1)));
    if (any_file && !literal.is_empty())
        || size.is_none_or(|n| n > MAX_TUPLES)
        || (head.group.is_some() && (literal.len() > 1 || colsep.is_some()))
    {
        return ask(
            acc,
            "`parallel` has input sources or grouping blastguard cannot combine into command \
lines (files mixed with items, too many tuples, grouping over several sources or columns)",
        );
    }
    let mut tuples: Vec<Vec<ArgvWord>> =
        if any_file || literal.is_empty() || literal.iter().any(|s| s.items.is_empty()) {
            Vec::new()
        } else {
            tuples_of(&literal)
        };
    if let Some(sep) = &colsep {
        // `--colsep` is a Perl regexp. Only what the `regex` crate reads the
        // same way is split: it must compile, have no capture groups (Perl
        // keeps them as columns) and never match the empty string.
        let Some(sep) = colsep_regex(sep) else {
            return ask(
                acc,
                "`parallel --colsep` is a regular expression blastguard cannot evaluate the \
way parallel does, so it cannot tell which columns the items split into",
            );
        };
        let sep = &sep;
        tuples = tuples
            .iter()
            .map(|t| t.iter().flat_map(|it| columns(it, sep)).collect())
            .collect();
    }
    match head.group {
        Some(Group::All) if !tuples.is_empty() => {
            tuples = vec![tuples.into_iter().flatten().collect()];
        }
        Some(Group::Count(n)) => {
            let flat: Vec<ArgvWord> = tuples.into_iter().flatten().collect();
            tuples = flat.chunks(n).map(<[ArgvWord]>::to_vec).collect();
        }
        _ => {}
    }

    // Files parallel writes, and the directory it runs in.
    let raw_value = |(at, attached): (usize, bool)| {
        words.get(at).map(|w| {
            name_to_column(
                &if attached {
                    w.raw
                        .split_once('=')
                        .map_or(w.raw.clone(), |(_, v)| v.to_string())
                } else {
                    w.raw.clone()
                },
                &names,
            )
        })
    };
    // Option values parallel itself executes.
    let text_value = |(at, attached): (usize, bool)| {
        words.get(at).map(|w| {
            if attached {
                w.text
                    .split_once('=')
                    .map_or(w.text.clone(), |(_, v)| v.to_string())
            } else {
                w.text.clone()
            }
        })
    };
    for &(kind, at) in &head.exec {
        let Some(value) = text_value(at) else {
            continue;
        };
        match kind {
            Exec::Perl => {
                if value.is_empty() || !value.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    for lit in perl_literals(&value) {
                        if let Some(d) = acc.record(detect_bash(&lit, depth + 1, ctx)) {
                            return d;
                        }
                    }
                    return ask(
                        acc,
                        "a `parallel` option value is a perl expression parallel evaluates, which \
blastguard cannot read",
                    );
                }
            }
            Exec::Shell => {
                if let Some(d) = acc.record(detect_bash(&value, depth + 1, ctx)) {
                    return d;
                }
                return ask(
                    acc,
                    "`parallel --limit` runs a shell command before each job, which blastguard \
does not treat as harmless",
                );
            }
            Exec::Program => {
                let mut words = value.split_whitespace();
                let known = words
                    .next()
                    .is_some_and(|w| COMPRESSORS.contains(&normalized_command(w).as_str()))
                    && words.all(|w| w.starts_with('-'));
                if !known {
                    if let Some(d) = acc.record(detect_bash(&value, depth + 1, ctx)) {
                        return d;
                    }
                    return ask(
                        acc,
                        "`parallel` runs the program of `--compress-program` / \
`--decompress-program` on every job's output, and it is not a known compressor",
                    );
                }
            }
        }
    }
    for &o in &head.outputs {
        let Some(value) = raw_value(o) else { continue };
        // `--joblog +FILE` appends to FILE.
        let value = value.strip_prefix('+').unwrap_or(&value).to_string();
        for target in per_tuple(&value, &tuples, replace) {
            if let Some(d) = acc.record(detect_bash(&format!("touch {target}"), depth + 1, ctx)) {
                return d;
            }
            // A file written outside the working tree (the home directory, or
            // anywhere else absolute that is not under the session's cwd) is
            // not a side effect of a harmless command.
            let bare = target.trim_matches(['\'', '"']);
            // The tokenizer already expands a leading `~` with the process's
            // HOME, so compare with that as well as with the scope's home.
            let process_home = std::env::var("HOME").ok();
            let under = |dir: &str| bare.starts_with(&format!("{}/", dir.trim_end_matches('/')));
            let in_home = bare.starts_with('~')
                || ctx.scope.home_real().is_some_and(under)
                || process_home.as_deref().is_some_and(under);
            let in_cwd = ctx
                .scope
                .session_cwd()
                .is_some_and(|c| bare.starts_with(&format!("{}/", c.trim_end_matches('/'))));
            if in_home && !in_cwd {
                return ask(
                    acc,
                    "`parallel` writes a job log, results or returned file into the home \
directory outside the working tree, so blastguard cannot treat it as harmless",
                );
            }
        }
    }
    let workdirs: Vec<String> = head
        .workdir
        .and_then(raw_value)
        .map(|d| per_tuple(&d, &tuples, replace))
        .unwrap_or_default()
        .into_iter()
        .map(|d| tilde_again(&d))
        .collect();
    // What parallel does at the `--wd` place (it may create it) is not
    // observable here, so a system directory is not a place to run in.
    for dir in &workdirs {
        if crate::scope::is_inside_system_dir(dir.trim_matches(['\'', '"'])) {
            return ask(
                acc,
                "`parallel --wd` runs every job inside a system directory, so blastguard cannot \
treat what it runs there as harmless",
            );
        }
    }
    let in_workdir = |lines: Vec<String>| -> Vec<String> {
        if workdirs.is_empty() {
            return lines;
        }
        // Each job runs in the directory its own tuple names.
        let mut out = Vec::new();
        for (k, line) in lines.iter().enumerate() {
            let dir = workdirs.get(k).or_else(|| workdirs.first());
            out.push(match dir {
                Some(d) => format!("cd {d} && {line}"),
                None => line.clone(),
            });
        }
        out
    };

    let Some(start) = head.command_start else {
        // No command word: each tuple is a command line.
        let lines = tuples
            .iter()
            .map(|tuple| {
                tuple
                    .iter()
                    .map(|it| item_value("", it, true))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        for line in in_workdir(lines) {
            if let Some(d) = acc.record(detect_bash(&line, depth + 1, ctx)) {
                return d;
            }
        }
        if unknown_input {
            return ask(
                acc,
                "`parallel` without a command runs its input items as commands, and those come \
from a file, a redirect or an expansion, so blastguard cannot read them",
            );
        }
        return acc.finish();
    };

    // Without -q the subshell re-reads the words' TEXT (quotes already removed).
    let ctext: Vec<String> = texts[start..end]
        .iter()
        .map(|t| {
            if head.quote {
                shell_quote(t)
            } else {
                (*t).to_string()
            }
        })
        .collect();
    let command_texts = &texts[start..end];
    // Words that may be the program: the first, and those behind a wrapper.
    let candidates = command_candidates(command_texts);
    let in_command_position = |k: usize| k == 0 || candidates.contains(&k);
    let placeholders = ctext.iter().any(|w| has_placeholder(w, replace));

    let lines: Vec<String> = if tuples.is_empty() {
        // Items nobody can read (a file, stdin, none): the command line as
        // `xargs` judges it, the replacement strings standing for nothing.
        // When items do arrive (a file, stdin, an expansion) each stands for
        // an expansion nobody can resolve, so a command that is destructive
        // for an operand it cannot read is judged as such (`chmod 000 "$X"`).
        let unknown_item = ArgvWord {
            raw: OPAQUE_VALUE.to_string(),
            text: String::new(),
            determined: false,
            glob: false,
        };
        let items: Vec<ArgvWord> = if unknown_input && !head.pipe {
            vec![unknown_item; 9]
        } else {
            Vec::new()
        };
        let mut words: Vec<String> = ctext
            .iter()
            .enumerate()
            .map(|(k, w)| expand(w, &items, in_command_position(k), replace))
            .collect();
        if !placeholders && !items.is_empty() {
            words.push(OPAQUE_VALUE.to_string());
        }
        vec![words.join(" ")]
    } else if placeholders {
        tuples
            .iter()
            .map(|tuple| {
                ctext
                    .iter()
                    .enumerate()
                    .map(|(k, w)| expand(w, tuple, in_command_position(k), replace))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    } else {
        // One job per tuple, the tuple appended to the command.
        tuples
            .iter()
            .map(|tuple| {
                let mut line = ctext.clone();
                line.extend(tuple.iter().map(|it| item_value("", it, false)));
                line.join(" ")
            })
            .collect()
    };
    for line in in_workdir(lines) {
        if let Some(d) = acc.record(detect_bash(&line, depth + 1, ctx)) {
            return d;
        }
    }

    // A replacement string in command position makes the INPUT choose the
    // program: every line above was judged, but the choice itself is data.
    let program_from_input = command_texts.iter().enumerate().any(|(k, w)| {
        let lead = w.trim_start();
        // Only the first word: behind a wrapper the expanded line is itself
        // judged with the item in command position (`nice rm ~`).
        k == 0
            && (replace
                .custom
                .is_some_and(|s| !s.is_empty() && lead.starts_with(s))
                || (lead.starts_with('{')
                    && placeholder_at(lead, replace.plus)
                        .is_some_and(|(_, col, form)| replaces(replace, col, form))))
    });
    if program_from_input && !tuples.is_empty() {
        return ask(
            acc,
            "`parallel` takes the program to run from its input items, so blastguard cannot treat \
the command lines it built as the whole story",
        );
    }
    // Unknown input (or `--pipe` data) run as code: a replacement string in
    // command position, a shell, an interpreter.
    if (unknown_input || head.pipe) && runs_input_as_code(command_texts, replace) {
        return ask(
            acc,
            "`parallel` hands input items from a file, a redirect, an expansion or `--pipe` to a \
shell, an interpreter or the command position, so they are executed as code blastguard cannot read",
        );
    }
    // A remover on a file's contents: the removed paths are unknown.
    if file_fed && remover_in(command_texts).is_some() {
        return ask(
            acc,
            "`parallel` removes the paths listed in a file that is not on the command line, so \
blastguard cannot read what it deletes",
        );
    }
    acc.finish()
}

/// Whether `word` holds a `{` that no `}` follows (a replacement string cut off).
fn unclosed_brace(word: &str) -> bool {
    word.rfind('{')
        .is_some_and(|open| !word[open..].contains('}'))
}

/// `parallel [OPTIONS] CMD … ::: items` (and `sem`): see the module doc. `rest`
/// are the whitespace tokens after the program, `seg` the segment they were
/// split from (the words are read off it so quoting survives).
///
/// Holds no judgment of its own beyond the Asks above: the verdict enters the
/// facts as `exec.payload` (+ reason); the find/xargs rules decide.
pub(in crate::detect) fn parallel_decision(
    rest: &[&str],
    seg: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let mut facts = FindXargsFacts::new("xargs", "payload");
    if depth >= MAX_SHELL_DEPTH {
        set_payload_from(&mut facts, &depth_exhausted());
        return judge(&facts);
    }
    let mut acc = VerdictAcc::default();
    // With `--plus` a replacement string such as `{/X/;}` rewrites item text, so
    // an UNQUOTED `;` (or `&`, `|`) inside it is a command separator to the
    // shell: the segment ends inside the string and the rest of the call (the
    // `}` and the items) is a different command. What this stage would run is
    // then not what the words show: cannot determine, Ask.
    if head_of(rest).plus && rest.last().is_some_and(|w| unclosed_brace(w)) {
        let d = Decision::ask(
            "`parallel --plus` replacement string is cut by a shell separator, so what it \
substitutes and runs cannot be read",
        );
        set_payload_from(&mut facts, &d);
        return judge(&facts);
    }
    // BASELINE: each non-option word before the first marker, as a command line.
    let end = rest
        .iter()
        .position(|t| INPUT_MARKERS.contains(t))
        .unwrap_or(rest.len());
    let words = &rest[..end];
    for (i, w) in words.iter().enumerate() {
        if w.is_empty() || w.starts_with('-') {
            continue;
        }
        if let Some(d) = acc.record(detect_bash(&words[i..].join(" "), depth + 1, ctx)) {
            set_payload_from(&mut facts, &d);
            return judge(&facts);
        }
    }
    // REDUCTION.
    let text = faithful_tail(seg, rest, 0).map_or_else(|| rest.join(" "), str::to_string);
    let verdict = match acc.record(reduce(&text, depth, ctx)) {
        Some(d) => d,
        None => acc.finish(),
    };
    set_payload_from(&mut facts, &verdict);
    judge(&facts)
}
