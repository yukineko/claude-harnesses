//! GNU `parallel`, reduced to the direct command lines it runs.
//!
//! `parallel [OPTIONS] CMD … ::: items` starts, for each input tuple (one item
//! of a single source, or one combination across several sources), ONE job:
//! CMD with the tuple substituted for the replacement strings (or appended
//! when there are none). Without `-q` parallel joins the words the outer shell
//! left (quotes already removed) with spaces and a SUBSHELL reads that text
//! again, so `parallel echo 'x; rm -rf ~' ::: a` runs `echo x; rm -rf ~ a`.
//! This module builds those command lines — from the unquoted word texts, or
//! quoted again under `-q` — and hands each to `detect_bash`, the judge of the
//! direct form, then keeps the strictest verdict: `parallel gzip ::: *.log` is
//! Allow exactly when `gzip *.log` is, `parallel {} -rf ~ ::: rm` is
//! `rm -rf ~`. `--wd DIR` makes each line `cd DIR && LINE`.
//!
//! What cannot be reduced is Ask, never Allow: an option outside the arity
//! tables (the command word cannot be located), a replacement string the
//! tables do not know how to redefine or a perl expression `{= =}`, grouping
//! (`-N` `-n` `-m` `-X` `-L` `--colsep`) and linked sources (`:::+`) whose
//! tuples are not modelled, sources that mix files with literal items, an
//! option value that may or may not be the command, and — for a shell, an
//! interpreter, `eval` or a replacement string in command position (also
//! behind a wrapper such as `nice`) — input items from stdin or a file (the
//! items are executed as code).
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
/// the sources instead of combining them.
const INPUT_MARKERS: &[&str] = &[":::", "::::", ":::+", "::::+"];
const FILE_MARKERS: &[&str] = &["::::", "::::+"];
/// More tuples than this are not enumerated (Ask).
const MAX_TUPLES: usize = 256;

/// Option arity. A value-taking option's value is not the command word; an
/// OPTIONAL-value option's next word may be its value or the command (cannot
/// be told: Ask); an option in no table leaves the command position
/// undetermined (Ask).
const VALUE_SHORT: &str = "jPSaNndELC";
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
    "header",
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
];
const OPTIONAL_LONG: &[&str] = &["max-lines", "eof"];
const FLAG_LONG: &[&str] = &[
    "group",
    "ungroup",
    "keep-order",
    "null",
    "xargs",
    "pipe",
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
    "quote",
    "files",
    "semaphore",
    "no-notice",
    "will-cite",
    "silent",
    "interactive",
];
/// Options that redefine or add replacement strings (`-I`/`-i` too): the
/// substitution below no longer describes the command line.
const REPLACE_SHORT: &str = "Ii";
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
/// Options that group several items into one job (or split one item into
/// columns): the tuples are not the single items modelled here.
const GROUPING_SHORT: &str = "NnLlmX";
const GROUPING_LONG: &[&str] = &[
    "max-args",
    "max-replace-args",
    "max-lines",
    "xargs",
    "colsep",
    "col-sep",
];
/// Options whose value is a file parallel WRITES (judged as a write target).
const OUTPUT_LONG: &[&str] = &["joblog", "results", "res", "tmpdir", "tempdir"];
/// Options naming the separator that starts the items (replacing `:::`).
const SEPARATOR_LONG: &[&str] = &["argsep", "arg-sep"];
/// Options naming the directory every job runs in.
const WORKDIR_LONG: &[&str] = &["workdir", "wd"];
/// Options keeping each command word quoted (no subshell re-reading).
const QUOTE_LONG: &[&str] = &["quote"];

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
    /// A replacement-string option: `{}` etc. no longer mean what the table says.
    custom_replace: bool,
    /// A grouping / column option: tuples are not modelled.
    grouping: bool,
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
            head.grouping |= GROUPING_LONG.contains(&name);
            head.quote |= QUOTE_LONG.contains(&name);
            if name == "arg-file" {
                head.file_fed = true;
            }
            if OPTIONAL_LONG.contains(&name) {
                if value.is_none() && i + 1 < words.len() {
                    head.unknown_option = true;
                    return;
                }
                i += 1;
            } else if VALUE_LONG.contains(&name) {
                if SEPARATOR_LONG.contains(&name) {
                    match value.or_else(|| words.get(i + 1).copied()) {
                        Some(v) => head.sep = Some(v.to_string()),
                        None => {
                            head.unknown_option = true;
                            return;
                        }
                    }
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
                i += 1;
            } else {
                head.unknown_option = true;
                return;
            }
            continue;
        }
        let mut consumed = 1;
        for (at, c) in t[1..].char_indices() {
            let last = at + c.len_utf8() == t.len() - 1;
            if REPLACE_SHORT.contains(c) {
                head.custom_replace = true;
                return;
            }
            head.grouping |= GROUPING_SHORT.contains(c);
            head.quote |= c == 'q';
            if VALUE_SHORT.contains(c) {
                if c == 'a' {
                    head.file_fed = true;
                }
                if last {
                    consumed = 2;
                }
                break;
            }
            if OPTIONAL_SHORT.contains(c) {
                // Attached text is the value; standalone, the next word is
                // either the value or the command.
                if last && i + 1 < words.len() {
                    head.unknown_option = true;
                    return;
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

fn has_placeholder(text: &str) -> bool {
    text.char_indices()
        .any(|(i, c)| c == '{' && placeholder_at(&text[i..]).is_some())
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
/// `{}` is every item of the tuple, `{N}` the Nth.
fn expand(word: &str, tuple: &[&ArgvWord], command_position: bool) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        match placeholder_at(&rest[open..]) {
            Some((len, col, form)) => {
                let value = match col {
                    None => tuple
                        .iter()
                        .map(|it| item_value(form, it, command_position))
                        .collect::<Vec<_>>()
                        .join(" "),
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

/// Every combination of one item per source, in order.
fn tuples_of<'a>(sources: &[&Vec<&'a ArgvWord>]) -> Vec<Vec<&'a ArgvWord>> {
    let mut tuples: Vec<Vec<&ArgvWord>> = vec![Vec::new()];
    for src in sources {
        let mut next = Vec::new();
        for t in &tuples {
            for it in src.iter() {
                let mut t2 = t.clone();
                t2.push(*it);
                next.push(t2);
            }
        }
        tuples = next;
    }
    tuples
}

/// Record an Ask and finish: the strictest of it and what was seen so far.
fn ask(mut acc: VerdictAcc, why: &str) -> Decision {
    match acc.record(Decision::ask(why.to_string())) {
        Some(d) => d,
        None => acc.finish(),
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
    if head.unknown_option
        || head.custom_replace
        || head.grouping
        || words[..options_end].iter().any(|w| !w.determined)
    {
        return ask(
            acc,
            "`parallel` has an option blastguard does not model (or one it cannot read), so it \
cannot tell which command lines the items are substituted into",
        );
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
        if let Some(target) = raw_value(o) {
            if let Some(d) = acc.record(detect_bash(&format!("touch {target}"), depth + 1, ctx)) {
                return d;
            }
        }
    }
    let workdir = head.workdir.and_then(raw_value);

    // Input sources: `(is a file, its items)`; one tuple per combination.
    let mut sources: Vec<(bool, Vec<&ArgvWord>)> = Vec::new();
    let mut linked = false;
    if let Some(start) = head.items_start {
        for w in &words[start..] {
            if is_marker(&w.text, &head.sep) {
                linked |= w.text.ends_with('+');
                sources.push((FILE_MARKERS.contains(&w.text.as_str()), Vec::new()));
            } else if let Some(last) = sources.last_mut() {
                last.1.push(w);
            }
        }
    }
    let any_file = sources.iter().any(|s| s.0);
    let literal_sources: Vec<&Vec<&ArgvWord>> =
        sources.iter().filter(|s| !s.0).map(|s| &s.1).collect();
    let size = literal_sources
        .iter()
        .try_fold(1usize, |n, s| n.checked_mul(s.len().max(1)));
    if linked || (sources.len() > 1 && any_file) || size.is_none_or(|n| n > MAX_TUPLES) {
        return ask(
            acc,
            "`parallel` has linked, file-mixed or very many input sources, so blastguard cannot \
enumerate the command lines they make",
        );
    }
    let file_fed = head.file_fed || argv.stdin_redirect || any_file;
    let items_unknown = literal_sources
        .iter()
        .any(|s| s.iter().any(|w| !w.determined));
    let stdin_fed = head.items_start.is_none() && !file_fed;
    let unknown_input = file_fed || stdin_fed || items_unknown;
    let tuples: Vec<Vec<&ArgvWord>> = if literal_sources.iter().any(|s| s.is_empty()) {
        Vec::new()
    } else if any_file || literal_sources.is_empty() {
        Vec::new()
    } else {
        tuples_of(&literal_sources)
    };
    let in_workdir = |line: String| match &workdir {
        Some(dir) => format!("cd {dir} && {line}"),
        None => line,
    };

    let Some(start) = head.command_start else {
        // No command word: each tuple is a command line.
        for tuple in &tuples {
            let line = tuple
                .iter()
                .map(|it| item_value("", it, true))
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(d) = acc.record(detect_bash(&in_workdir(line), depth + 1, ctx)) {
                return d;
            }
        }
        if unknown_input {
            return ask(
                acc,
                "`parallel` without a command runs its input items as commands, and those come \
from stdin, a file or an expansion, so blastguard cannot read them",
            );
        }
        return acc.finish();
    };

    let end = head.items_start.unwrap_or(words.len());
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
    if ctext.iter().any(|w| w.contains("{=")) {
        return ask(
            acc,
            "`parallel` has a perl replacement expression `{= … =}`, which blastguard cannot read",
        );
    }
    // Words that may be the program: the first, and those behind a wrapper.
    let candidates = command_candidates(command_texts);
    let in_command_position = |k: usize| k == 0 || candidates.contains(&k);
    let placeholders = ctext.iter().any(|w| has_placeholder(w));
    let item_is_command = ctext
        .iter()
        .enumerate()
        .any(|(k, w)| in_command_position(k) && has_placeholder(w));

    let lines: Vec<String> = if tuples.is_empty() {
        vec![ctext.join(" ")]
    } else if placeholders {
        tuples
            .iter()
            .map(|tuple| {
                ctext
                    .iter()
                    .enumerate()
                    .map(|(k, w)| expand(w, tuple, in_command_position(k)))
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
    for line in lines {
        if let Some(d) = acc.record(detect_bash(&in_workdir(line), depth + 1, ctx)) {
            return d;
        }
    }

    // Unknown input run as code: a replacement string in command position, a
    // shell, an interpreter.
    let runs_code = item_is_command
        || candidates.iter().any(|&j| {
            let c = normalized_command(command_texts[j]);
            is_shell(&c) || is_code_interpreter(&c) || c == "eval"
        });
    if unknown_input && runs_code {
        return ask(
            acc,
            "`parallel` hands input items from stdin, a file or an expansion to a shell, an \
interpreter or the command position, so they are executed as code blastguard cannot read",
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

/// `parallel [OPTIONS] CMD … ::: items`: see the module doc. `rest` are the
/// whitespace tokens after `parallel`, `seg` the segment they were split from
/// (the words are read off it so quoting survives).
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
    let text = faithful_tail(seg, rest, 0).map_or_else(|| rest.join(" "), str::to_string);
    set_payload_from(&mut facts, &reduce(&text, depth, ctx));
    judge(&facts)
}
