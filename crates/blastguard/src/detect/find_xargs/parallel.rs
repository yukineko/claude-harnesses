//! GNU `parallel`, reduced to the direct command lines it runs.
//!
//! `parallel [OPTIONS] CMD … ::: items` runs, for each item, ONE shell command
//! line: CMD with the item substituted for the replacement strings (or
//! appended when there are none). This module builds those command lines and
//! hands each to `detect_bash`, the judge of the direct form, then keeps the
//! strictest verdict — `parallel gzip ::: *.log` is Allow exactly when
//! `gzip *.log` is, `parallel {} -rf ~ ::: rm` is `rm -rf ~`.
//!
//! What cannot be reduced is Ask, never Allow: an option outside the arity
//! tables (the command word cannot be located), a replacement string the
//! tables do not know how to redefine, an option value that may or may not be
//! the command, and — for a shell, an interpreter or a placeholder command —
//! input items from stdin or a file (the items are executed as code).
//!
//! Tables are data; the control flow below only reads them.

use super::super::git_stage::{shell_argv, ArgvWord};
use super::super::{
    command_candidates, depth_exhausted, detect_bash, faithful_tail, is_code_interpreter, is_shell,
    normalized_command, Ctx, Decision, VerdictAcc, MAX_SHELL_DEPTH,
};
use super::{judge, set_payload_from, FindXargsFacts};

/// Input-source markers: everything from the first one on is DATA for the
/// command. `::::` / `::::+` read the items from FILES.
const INPUT_MARKERS: &[&str] = &[":::", "::::", ":::+", "::::+"];
const FILE_MARKERS: &[&str] = &["::::", "::::+"];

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
/// Options whose value is a file parallel WRITES (judged as a write target).
const OUTPUT_LONG: &[&str] = &["joblog", "results", "res", "tmpdir", "tempdir"];
/// Options naming the separator that starts the items.
const SEPARATOR_LONG: &[&str] = &["argsep", "arg-sep"];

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
    /// Words that hold a written file's name: (word index, value attached
    /// after `=`).
    outputs: Vec<(usize, bool)>,
}

fn is_marker(t: &str, sep: &Option<String>) -> bool {
    INPUT_MARKERS.contains(&t) || sep.as_deref() == Some(t)
}

fn head_of(words: &[&str]) -> Head {
    let mut head = Head::default();
    let mut sep: Option<String> = None;
    let mut i = 0;
    while i < words.len() {
        let t = words[i];
        if is_marker(t, &sep) {
            head.items_start = Some(i);
            return head;
        }
        if t == "--" {
            match words.get(i + 1) {
                Some(next) if !is_marker(next, &sep) => head.command_start = Some(i + 1),
                Some(_) => {
                    head.items_start = Some(i + 1);
                    return head;
                }
                None => {}
            }
            break;
        }
        if t.is_empty() || !t.starts_with('-') || t == "-" {
            head.command_start = Some(i);
            break;
        }
        if let Some(long) = t.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            if REPLACE_LONG.contains(&name) {
                head.custom_replace = true;
                return head;
            }
            if name == "arg-file" {
                head.file_fed = true;
            }
            if OPTIONAL_LONG.contains(&name) {
                if value.is_none() && i + 1 < words.len() {
                    head.unknown_option = true;
                    return head;
                }
                i += 1;
            } else if VALUE_LONG.contains(&name) {
                if SEPARATOR_LONG.contains(&name) {
                    match value.or_else(|| words.get(i + 1).copied()) {
                        Some(v) => sep = Some(v.to_string()),
                        None => {
                            head.unknown_option = true;
                            return head;
                        }
                    }
                }
                if OUTPUT_LONG.contains(&name) {
                    head.outputs.push(if value.is_some() {
                        (i, true)
                    } else {
                        (i + 1, false)
                    });
                }
                i += if value.is_some() { 1 } else { 2 };
            } else if FLAG_LONG.contains(&name) {
                i += 1;
            } else {
                head.unknown_option = true;
                return head;
            }
            continue;
        }
        let mut consumed = 1;
        for (at, c) in t[1..].char_indices() {
            let last = at + c.len_utf8() == t.len() - 1;
            if REPLACE_SHORT.contains(c) {
                head.custom_replace = true;
                return head;
            }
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
                    return head;
                }
                break;
            }
            if !FLAG_SHORT.contains(c) {
                head.unknown_option = true;
                return head;
            }
        }
        i += consumed;
    }
    if let Some(c) = head.command_start {
        head.items_start = (c..words.len()).find(|&j| is_marker(words[j], &sep));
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
    let end = tokens.len();
    remover_in(&tokens[start..end])
}

/// Replacement strings of parallel's default table: `{}` `{.}` `{/}` `{//}`
/// `{/.}` `{#}` `{%}`, and `{N}` / `{N.}` / `{N/}` / `{N//}` / `{N/.}` for a
/// column. Returns the end (exclusive) and the form (`""`, `.`, `/`, `//`,
/// `/.`, `#`, `%`) of the one starting at `s[0] == '{'`.
fn placeholder_at(s: &str) -> Option<(usize, &str)> {
    let close = s.find('}')?;
    let inner = &s[1..close];
    if inner == "#" || inner == "%" {
        return Some((close + 1, inner));
    }
    let form = inner.trim_start_matches(|c: char| c.is_ascii_digit());
    matches!(form, "" | "." | "/" | "//" | "/.").then_some((close + 1, form))
}

fn has_placeholder(raw: &str) -> bool {
    raw.char_indices()
        .any(|(i, c)| c == '{' && placeholder_at(&raw[i..]).is_some())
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

/// `word` (as written) with the replacement strings filled in for `item`.
fn expand(word: &str, item: &ArgvWord, command_position: bool) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        match placeholder_at(&rest[open..]) {
            Some((len, form)) => {
                out.push_str(&item_value(form, item, command_position));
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

fn ask(acc: &mut VerdictAcc, why: &str) -> Option<Decision> {
    acc.record(Decision::ask(why.to_string()))
}

/// The strictest verdict over the command lines `parallel` runs for `text`
/// (the words after `parallel`, as written).
fn reduce(text: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    let mut acc = VerdictAcc::default();
    let Ok(argv) = shell_argv(text) else {
        return ask(
            &mut acc,
            "blastguard cannot split the `parallel` command line into words, so it cannot read \
what it runs",
        )
        .unwrap_or_else(|| acc.finish());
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
        || words[..options_end].iter().any(|w| !w.determined)
    {
        let why = "`parallel` has an option blastguard does not model (or one it cannot read), so \
it cannot tell what command line the items are substituted into";
        return ask(&mut acc, why).unwrap_or_else(|| acc.finish());
    }

    // Files parallel writes: judged as the write target they are.
    for &(at, attached) in &head.outputs {
        let Some(w) = words.get(at) else { continue };
        let target = if attached {
            w.raw.split_once('=').map_or(w.raw.as_str(), |(_, v)| v)
        } else {
            w.raw.as_str()
        };
        if let Some(d) = acc.record(detect_bash(&format!("touch {target}"), depth + 1, ctx)) {
            return d;
        }
    }

    // Items: literal ones are on the command line, the others are not.
    let mut literal: Vec<&ArgvWord> = Vec::new();
    let mut file_fed = head.file_fed || argv.stdin_redirect;
    let mut items_unknown = false;
    if let Some(start) = head.items_start {
        let mut from_file = false;
        for w in &words[start..] {
            if INPUT_MARKERS.contains(&w.text.as_str()) {
                from_file = FILE_MARKERS.contains(&w.text.as_str());
                file_fed |= from_file;
            } else if from_file {
                // names a file, not an item
            } else if !w.determined {
                items_unknown = true;
                literal.push(w);
            } else {
                literal.push(w);
            }
        }
    }
    let stdin_fed = head.items_start.is_none() && !file_fed;
    let unknown_input = file_fed || stdin_fed || items_unknown;

    let Some(start) = head.command_start else {
        // No command word: each item is a command line.
        for item in &literal {
            let line = item_value("", item, true);
            if let Some(d) = acc.record(detect_bash(&line, depth + 1, ctx)) {
                return d;
            }
        }
        if unknown_input {
            if let Some(d) = ask(
                &mut acc,
                "`parallel` without a command runs its input items as commands, and those come \
from stdin, a file or an expansion, so blastguard cannot read them",
            ) {
                return d;
            }
        }
        return acc.finish();
    };

    let end = head.items_start.unwrap_or(words.len());
    let command = &words[start..end];
    let command_texts = &texts[start..end];
    let item_is_command = has_placeholder(&command[0].raw);
    let placeholders = command.iter().any(|w| has_placeholder(&w.raw));

    let lines: Vec<String> = if literal.is_empty() {
        vec![command
            .iter()
            .map(|w| w.raw.as_str())
            .collect::<Vec<_>>()
            .join(" ")]
    } else if placeholders {
        literal
            .iter()
            .map(|item| {
                command
                    .iter()
                    .enumerate()
                    .map(|(k, w)| expand(&w.raw, item, k == 0))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    } else {
        let mut line: Vec<String> = command.iter().map(|w| w.raw.clone()).collect();
        line.extend(literal.iter().map(|item| item_value("", item, false)));
        vec![line.join(" ")]
    };
    for line in lines {
        if let Some(d) = acc.record(detect_bash(&line, depth + 1, ctx)) {
            return d;
        }
    }

    // Unknown input run as code: a placeholder command, a shell, an interpreter.
    let runs_code = item_is_command
        || command_candidates(command_texts).into_iter().any(|j| {
            let c = normalized_command(command_texts[j]);
            is_shell(&c) || is_code_interpreter(&c) || c == "eval"
        });
    if unknown_input && runs_code {
        if let Some(d) = ask(
            &mut acc,
            "`parallel` hands input items from stdin, a file or an expansion to a shell, an \
interpreter or the command position, so they are executed as code blastguard cannot read",
        ) {
            return d;
        }
    }
    // A remover on a file's contents: the removed paths are unknown.
    if file_fed && remover_in(command_texts).is_some() {
        if let Some(d) = ask(
            &mut acc,
            "`parallel` removes the paths listed in a file that is not on the command line, so \
blastguard cannot read what it deletes",
        ) {
            return d;
        }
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
