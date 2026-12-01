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
//! tables do not know how to redefine (`--rpl`, `-i`, `--plus` …), a perl
//! expression `{= =}`, named columns (`--header`), grouping combined with
//! several sources or `--colsep`, sources mixing files with literal items, an
//! option value that may or may not be the command, and — for a shell, an
//! interpreter, `eval`, `--pipe` or a replacement string in command position
//! (also behind a wrapper such as `nice`) — input items from a file, a `<`
//! redirect or an expansion (the items are executed as code). Input arriving
//! on a PIPE is judged by [`piped_code`] at the call site that sees the
//! pipeline.
//!
//! Tables are data; the control flow below only reads them.

use super::super::git_stage::{shell_argv, ArgvWord};
use super::super::{
    command_candidates, depth_exhausted, detect_bash, faithful_tail, is_code_interpreter, is_shell,
    normalized_command, Ctx, Decision, VerdictAcc, MAX_SHELL_DEPTH,
};
use super::{judge, set_payload_from, FindXargsFacts};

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
const VALUE_SHORT: &str = "jPSaNndELCI";
const OPTIONAL_SHORT: &str = "lei";
const FLAG_SHORT: &str = "kmXxuvqt0p";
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
    "id",
    "semaphorename",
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
];
/// Options that redefine or add replacement strings (`-I STR` is modelled, the
/// rest is not): the default substitution no longer describes the command line.
const REPLACE_SHORT: &str = "i";
const REPLACE_LONG: &[&str] = &[
    "replace",
    "rpl",
    "extensionreplace",
    "er",
    "parens",
    "plus",
    "basenamereplace",
    "bnr",
    "dirnamereplace",
    "dnr",
    "seqreplace",
    "slotreplace",
];
/// Options whose value is a file parallel WRITES (judged as a write target).
const OUTPUT_LONG: &[&str] = &["joblog", "results", "res", "tmpdir", "tempdir", "return"];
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

impl Head {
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
            if REPLACE_SHORT.contains(c) {
                head.custom_replace = true;
                return;
            }
            head.quote |= c == 'q';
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
fn runs_input_as_code(command: &[&str], replace_str: Option<&str>) -> bool {
    command_candidates(command).into_iter().any(|j| {
        let c = normalized_command(command[j]);
        is_shell(&c)
            || is_code_interpreter(&c)
            || c == "eval"
            || has_placeholder(command[j], replace_str)
    }) || command
        .first()
        .is_some_and(|w| has_placeholder(w, replace_str))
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
        Some(start) => runs_input_as_code(&tokens[start..], head.replace_str.as_deref()),
    }
}

/// A replacement string of parallel's default table at `s[0] == '{'`: `{}`
/// `{.}` `{/}` `{//}` `{/.}` `{#}` `{%}`, and `{N}` / `{N.}` / `{N/}` /
/// `{N//}` / `{N/.}` for the Nth item of a tuple. Returns its length, the
/// column and the form (`""`, `.`, `/`, `//`, `/.`, `#`, `%`).
fn placeholder_at(s: &str) -> Option<(usize, Option<usize>, &str)> {
    let close = s.find('}')?;
    let inner = &s[1..close];
    if inner == "#" || inner == "%" {
        return Some((close + 1, None, inner));
    }
    let digits = inner.chars().take_while(char::is_ascii_digit).count();
    let form = &inner[digits..];
    if !matches!(form, "" | "." | "/" | "//" | "/.") {
        return None;
    }
    let col = if digits == 0 {
        None
    } else {
        inner[..digits].parse().ok()
    };
    Some((close + 1, col, form))
}

/// `text` holds a replacement string: `-I`'s STR when given, else the table's.
fn has_placeholder(text: &str, replace_str: Option<&str>) -> bool {
    match replace_str {
        Some(s) => text.contains(s),
        None => text
            .char_indices()
            .any(|(i, c)| c == '{' && placeholder_at(&text[i..]).is_some()),
    }
}

/// The text of `form` applied to the item `text` (`{.}` drops the extension,
/// `{/}` the directory, `{//}` keeps only the directory).
fn derived(form: &str, text: &str) -> String {
    let strip_ext = |s: &str| match s.rfind('.') {
        Some(dot) if dot > 0 && !s[dot..].contains('/') => s[..dot].to_string(),
        _ => s.to_string(),
    };
    let base = text.rsplit('/').next().unwrap_or(text);
    match form {
        "." => strip_ext(text),
        "/" => base.to_string(),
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
fn expand(
    word: &str,
    tuple: &[ArgvWord],
    command_position: bool,
    replace_str: Option<&str>,
) -> String {
    let joined = |form: &str| {
        tuple
            .iter()
            .map(|it| item_value(form, it, command_position))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if let Some(s) = replace_str {
        return word.replace(s, &joined(""));
    }
    let mut out = String::new();
    let mut rest = word;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        match placeholder_at(&rest[open..]) {
            Some((len, col, form)) => {
                let value = match col {
                    None => joined(form),
                    Some(n) => n
                        .checked_sub(1)
                        .and_then(|k| tuple.get(k))
                        .map(|it| item_value(form, it, command_position))
                        .unwrap_or_default(),
                };
                out.push_str(&value);
                rest = &rest[open + len..];
            }
            None => {
                out.push('{');
                rest = &rest[open + 1..];
            }
        }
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
fn columns(item: &ArgvWord, sep: &str) -> Vec<ArgvWord> {
    if sep.is_empty() || item.glob || !item.determined {
        return vec![item.clone()];
    }
    item.text
        .split(sep)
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
fn per_tuple(raw: &str, tuples: &[Vec<ArgvWord>], replace_str: Option<&str>) -> Vec<String> {
    if tuples.is_empty() || !has_placeholder(raw, replace_str) {
        vec![raw.to_string()]
    } else {
        tuples
            .iter()
            .map(|t| expand(raw, t, false, replace_str))
            .collect()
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
    let replace = head.replace_str.as_deref();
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
        return ask(
            acc,
            "`parallel` has a perl replacement expression `{= … =}`, which blastguard cannot read",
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
    let literal: Vec<&Source> = sources.iter().filter(|s| !s.file).collect();
    let file_fed = head.file_fed || argv.stdin_redirect || any_file;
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
        || (head.group.is_some() && (literal.len() > 1 || head.colsep.is_some()))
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
    if let Some(sep) = &head.colsep {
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
            if attached {
                w.raw
                    .split_once('=')
                    .map_or(w.raw.clone(), |(_, v)| v.to_string())
            } else {
                w.raw.clone()
            }
        })
    };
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
        .unwrap_or_default();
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
        vec![ctext.join(" ")]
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
            && match replace {
                Some(s) => lead.starts_with(s),
                None => lead.starts_with('{') && placeholder_at(lead).is_some(),
            }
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
