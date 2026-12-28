//! The "complex form" gate (user ruling 2026-12-11, `docs/specs/blastguard-policy.md` section 1):
//! a line that cannot be read, or spells a form of `rules/complex_forms.toml`, is a Deny ONLY when
//! it also shows a danger to what blastguard protects (the system and a minimum of the repo):
//!
//! * (a) a destructive / writing word together with a protected token (a path outside the working
//!   directory, `.git`, `main`, ...) or a value the line does not determine, or
//! * (b) something whose execution is not determined (`eval`, an undetermined command word, a
//!   pipe into a shell, `sudo`).
//!
//! Complexity alone is Allow. The danger is read from the TEXT, cheaply: no analysis. Zsh syntax,
//! brace expansion, `alias`, function definitions and so on are therefore only refused when a
//! destructive word sits on the same line. Everything is data in the table.

use super::ast::{self, Analysis, Context, Quoting, RedirOp, RedirTarget, SimpleCommand, Value};

struct Table {
    reason: String,
    command_words: Vec<String>,
    pipe_sinks: Vec<String>,
    pipe_wrappers: Vec<String>,
    exec_launched: Vec<String>,
    option_pairs: Vec<(String, String)>,
    command_word_prefixes: Vec<String>,
    xargs_replace: Vec<String>,
    write_verbs: Vec<String>,
    protected_prefixes: Vec<String>,
    protected_contains: Vec<String>,
    protected_words: Vec<String>,
    danger_alone: Vec<String>,
    text_pipe_sinks: Vec<String>,
    uncertain_command_words: Vec<String>,
    program_verbs: Vec<String>,
    git_write: Vec<String>,
}

fn strings(t: &toml::Table, key: &str) -> Option<Vec<String>> {
    Some(
        t.get(key)?
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    )
}

fn table() -> Option<&'static Table> {
    static T: std::sync::OnceLock<Option<Table>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let t: toml::Table = toml::from_str(include_str!("../../rules/complex_forms.toml")).ok()?;
        let pairs = t
            .get("option_pairs")?
            .as_array()?
            .iter()
            .filter_map(|p| {
                let p = p.as_array()?;
                Some((
                    p.first()?.as_str()?.to_string(),
                    p.get(1)?.as_str()?.to_string(),
                ))
            })
            .collect();
        Some(Table {
            reason: t.get("reason")?.as_str()?.to_string(),
            command_words: strings(&t, "command_words")?,
            pipe_sinks: strings(&t, "pipe_sinks")?,
            pipe_wrappers: strings(&t, "pipe_wrappers")?,
            exec_launched: strings(&t, "exec_launched")?,
            option_pairs: pairs,
            command_word_prefixes: strings(&t, "command_word_prefixes")?,
            xargs_replace: strings(&t, "xargs_replace_options")?,
            write_verbs: strings(&t, "write_verbs")?,
            protected_prefixes: strings(&t, "protected_prefixes")?,
            protected_contains: strings(&t, "protected_contains")?,
            protected_words: strings(&t, "protected_words")?,
            danger_alone: strings(&t, "danger_alone")?,
            text_pipe_sinks: strings(&t, "text_pipe_sinks")?,
            uncertain_command_words: strings(&t, "uncertain_command_words")?,
            program_verbs: strings(&t, "program_verbs")?,
            git_write: strings(&t, "git_write_subcommands")?,
        })
    })
    .as_ref()
}

fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The words of the line, cut cheaply at whitespace and shell punctuation (quotes included, so a
/// quoted word is still seen: a destructive word inside a string is a false Deny at worst).
fn text_tokens(cmd: &str) -> Vec<&str> {
    cmd.split(|c: char| c.is_whitespace() || ";&|()<>\"'`".contains(c))
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_protected(t: &Table, tok: &str) -> bool {
    // `of=/dev/disk0`, `--output=/etc/x`: the value after the first `=` is the path
    let path = tok.split_once('=').map_or(tok, |(_, v)| v);
    let path_hit = (path.starts_with('/')
        && (crate::scope::is_inside_system_dir(path) || path.starts_with("/dev/")))
        || path == "/"
        || path == "~"
        || path.starts_with("~/.");
    path_hit
        || t.protected_prefixes
            .iter()
            .any(|p| tok.starts_with(p.as_str()))
        || t.protected_contains
            .iter()
            .any(|p| tok.contains(p.as_str()))
        || t.protected_words.iter().any(|p| tok == p)
}

/// Does an unquoted brace word that survived the expansion at the entrance (a quoted, glob,
/// variable or range brace, too many words) name, by its pieces, a path outside the working
/// directory or inside `.git`? The restrictive reading of 0.2.1593.
fn brace_word_reaches_protected(t: &Table, raw: &str) -> bool {
    raw.split(['{', ',', '}']).any(|piece| {
        // The shell removes the quotes and an `of=` / `NAME=` prefix is part of the word:
        // `"/etc/"{a,b}` and `of=/dev/{a,b}` name `/etc/..` and `/dev/..`.
        let dequoted: String = piece.chars().filter(|c| !matches!(c, '"' | '\'')).collect();
        let value = match dequoted.split_once('=') {
            Some((n, v))
                if !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                v
            }
            _ => dequoted.as_str(),
        };
        is_protected_path(t, piece) || is_protected_path(t, value)
    })
}

/// A path piece outside the working directory or inside `.git`.
fn is_protected_path(t: &Table, piece: &str) -> bool {
    piece.starts_with('/')
        || piece.starts_with('~')
        || t.protected_contains.iter().any(|p| {
            p.starts_with('.') && piece.to_ascii_lowercase().contains(&p.to_ascii_lowercase())
        })
}

/// `cmd` with the contents of '...' and \"...\" removed (a word inside a string is data).
fn without_quoted(cmd: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    for c in cmd.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '\'' || c == '"' => quote = Some(c),
            None => out.push(c),
        }
    }
    out
}

/// Does the text show (a) a write verb with a protected token in the SAME command segment, or a
/// danger word on its own?
fn text_danger(t: &Table, cmd: &str, unreadable: bool) -> bool {
    let unquoted = without_quoted(cmd);
    let all = text_tokens(&unquoted);
    if all.iter().any(|w| {
        t.danger_alone
            .iter()
            .any(|d| d == base(w.trim_start_matches('=')))
    }) {
        return true;
    }
    for seg in cmd
        .split([';', '\n'])
        .flat_map(|s| s.split("&&"))
        .flat_map(|s| s.split("||"))
    {
        let toks = text_tokens(seg);
        let verb_at = toks.iter().position(|w| {
            let b = base(w);
            t.write_verbs.iter().any(|v| v == b)
                && (b != "git" || toks.iter().any(|x| t.git_write.iter().any(|g| g == x)))
        });
        // The verb's own spelling (`/usr/local/bin/node`) is where the program lives, not a
        // protected place it writes to: it is not the protected token of its own command.
        if let Some(at) = verb_at {
            if toks
                .iter()
                .enumerate()
                .any(|(i, w)| i != at && is_protected(t, w))
            {
                return true;
            }
        }
        // a redirect is a write too: `> /etc/x`
        if seg.contains('>')
            && toks
                .iter()
                .any(|w| w.starts_with('/') || w.starts_with('~'))
        {
            return true;
        }
    }
    if unreadable {
        // a pipe into a shell: `... | bash`
        let mut parts = cmd.split('|').skip(1);
        if parts.any(|seg| {
            seg.split_whitespace()
                .next()
                .is_some_and(|w| t.text_pipe_sinks.iter().any(|s| s == base(w)))
        }) {
            return true;
        }
    }
    false
}

/// An unquoted `{a,b}` / `{1..3}` (not `${…}`, not `{}`).
fn has_brace_expansion(raw: &str) -> bool {
    let b: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '{' && (i == 0 || b[i - 1] != '$') {
            let mut j = i + 1;
            let mut hit = false;
            while j < b.len() && b[j] != '}' {
                if b[j] == ',' || (b[j] == '.' && b.get(j + 1) == Some(&'.')) {
                    hit = true;
                }
                j += 1;
            }
            if j < b.len() && hit {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn lit(w: &ast::Word) -> Option<&str> {
    // `None` means "not a literal"; every caller below resolves that to the restrictive side.
    if let Value::Literal(s) = &w.value {
        Some(s.as_str())
    } else {
        None
    }
}

/// Is `w` an `NAME=value` assignment (the value may be any expansion)?
fn is_assignment_word(w: &ast::Word) -> bool {
    w.raw.split_once('=').is_some_and(|(n, _)| {
        !n.is_empty()
            && !n.starts_with(|c: char| c.is_ascii_digit())
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The command word reached through `env` / `command` / `nice` / `exec` (after their options,
/// option values and assignments) is not a literal: what runs is not determined, so it is
/// refused like the bare `"$X"` (item 105). `command -v` / `-V` only look a name up, so they
/// are not looked through; `env -S` is judged by its own reader.
fn wrapped_command_word_undetermined(argv: &[ast::Word]) -> bool {
    let mut i = 0;
    loop {
        let Some(name) = argv.get(i).and_then(lit).map(base) else {
            return false; // a non-literal head is judged by judge_command
        };
        i += 1;
        match name {
            "env" => {
                while let Some(w) = argv.get(i) {
                    let Some(s) = lit(w) else {
                        if is_assignment_word(w) {
                            i += 1;
                            continue;
                        }
                        return true;
                    };
                    if s == "--" || is_assignment_word(w) {
                        i += 1;
                    } else if s == "-S" || s.starts_with("--split-string") {
                        return false;
                    } else if matches!(s, "-u" | "-C" | "--unset" | "--chdir") {
                        i += 2;
                    } else if s.starts_with('-') && s.len() > 1 {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            "command" => {
                while let Some(s) = argv.get(i).and_then(lit) {
                    if s == "--" || s == "-p" {
                        i += 1;
                    } else if s.starts_with('-') && s.len() > 1 {
                        return false; // -v / -V (or an unknown option): lookup, not run
                    } else {
                        break;
                    }
                }
            }
            "nice" => {
                while let Some(s) = argv.get(i).and_then(lit) {
                    if s == "-n" || s == "--adjustment" {
                        i += 2;
                    } else if s == "--" || (s.starts_with('-') && s.len() > 1) {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            "exec" => {
                while let Some(s) = argv.get(i).and_then(lit) {
                    if s == "-a" {
                        i += 2;
                    } else if s == "--" || (s.starts_with('-') && s.len() > 1) {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            // Wrappers that start their command word after their own options and (for some) a
            // fixed operand (c8b4-2). A non-literal where an option is expected stops
            // option skipping, so the word there is judged as the command word (refused).
            "builtin" | "setsid" | "nohup" | "unbuffer" => {
                let Some(at) = skip_wrapper_options(argv, i, &[]) else {
                    return true;
                };
                i = at;
            }
            "timeout" => {
                let Some(at) =
                    skip_wrapper_options(argv, i, &["-k", "-s", "--kill-after", "--signal"])
                else {
                    return true;
                };
                i = at + 1;
            }
            "stdbuf" => {
                let Some(at) = skip_wrapper_options(
                    argv,
                    i,
                    &["-i", "-o", "-e", "--input", "--output", "--error"],
                ) else {
                    return true;
                };
                i = at;
            }
            "ionice" => {
                let Some(at) = skip_wrapper_options(
                    argv,
                    i,
                    &[
                        "-c",
                        "-n",
                        "-p",
                        "-P",
                        "-u",
                        "--class",
                        "--classdata",
                        "--pid",
                    ],
                ) else {
                    return true;
                };
                if argv[i..at]
                    .iter()
                    .filter_map(lit)
                    .any(|s| matches!(s, "-p" | "-P" | "-u" | "--pid" | "--pgid" | "--uid"))
                {
                    return false; // adjusts running processes, starts nothing
                }
                i = at;
            }
            "chrt" => {
                let Some(at) = skip_wrapper_options(
                    argv,
                    i,
                    &[
                        "-T",
                        "-P",
                        "-D",
                        "--sched-runtime",
                        "--sched-deadline",
                        "--sched-period",
                    ],
                ) else {
                    return true;
                };
                if argv[i..at]
                    .iter()
                    .filter_map(lit)
                    .any(|s| s == "-p" || s == "--pid")
                {
                    return false; // adjusts a running process, starts nothing
                }
                i = at + 1; // PRIO
            }
            "taskset" => {
                let Some(at) = skip_wrapper_options(argv, i, &[]) else {
                    return true;
                };
                if argv[i..at]
                    .iter()
                    .filter_map(lit)
                    .any(|s| s == "-p" || s == "--pid")
                {
                    return false;
                }
                i = at + 1; // MASK (or -c LIST)
            }
            "caffeinate" => {
                let Some(at) = skip_wrapper_options(argv, i, &["-t", "-w"]) else {
                    return true;
                };
                i = at;
            }
            "watch" => {
                let Some(at) = skip_wrapper_options(argv, i, &["-n", "--interval"]) else {
                    return true;
                };
                i = at;
            }
            "flock" => {
                let Some(at) = skip_wrapper_options(
                    argv,
                    i,
                    &["-w", "--timeout", "-E", "--conflict-exit-code"],
                ) else {
                    return true;
                };
                if argv[i..at]
                    .iter()
                    .filter_map(lit)
                    .any(|s| s.starts_with("-c") || s.starts_with("--command"))
                {
                    // `-c STRING` is handed to `sh -c`: the payload is read by
                    // `embedded_shell::flock_dash_c_operand` and judged there like any
                    // `sh -c` program (an undetermined one is refused by that reader,
                    // not here), so this arm starts no command word of its own.
                    return false;
                }
                i = at + 1; // FILE
            }
            _ => return false,
        }
        // `timeout 5 -- CMD`, `taskset -c 0 -- CMD`: the wrapper's operands (DURATION, MASK,
        // PRIO) come before the `--` that ends its options, so the option skipper stopped
        // short of it; the next word is the command word (review a586 N2).
        if argv.get(i).and_then(lit) == Some("--") {
            i += 1;
        }
        match argv.get(i) {
            None => return false,
            Some(w) if lit(w).is_none() => return true,
            Some(_) => {}
        }
    }
}

/// Index of the first word after a wrapper's own options. `with_value` lists options whose value
/// is the NEXT word (attached forms like `-oL` / `--signal=KILL` are one word). A non-literal
/// word that is not option-shaped ends the options (it is then judged as the command word /
/// operand). A non-literal word that IS option-shaped (`-k"$K"`, `--signal="$S"`) cannot be
/// classified (value-taking or not), so the operands after it cannot be aligned: `None`,
/// which callers resolve to refusal.
fn skip_wrapper_options(argv: &[ast::Word], mut i: usize, with_value: &[&str]) -> Option<usize> {
    while let Some(w) = argv.get(i) {
        let Some(s) = lit(w) else {
            if w.raw.starts_with('-') {
                return None;
            }
            break;
        };
        if s == "--" {
            return Some(i + 1);
        }
        if !(s.starts_with('-') && s.len() > 1) {
            break;
        }
        i += if with_value.contains(&s) { 2 } else { 1 };
    }
    Some(i.min(argv.len()))
}

/// The first word an `xargs` invocation starts (after its own options).
fn xargs_start(argv: &[ast::Word]) -> Option<&ast::Word> {
    let mut i = 1;
    while i < argv.len() {
        // a word that is not a literal is returned as the started command (judged as a launch)
        let Some(w) = lit(&argv[i]) else {
            return Some(&argv[i]);
        };
        if !w.starts_with('-') {
            return Some(&argv[i]);
        }
        let takes = matches!(
            w,
            "-I" | "-n" | "-P" | "-L" | "-s" | "-d" | "-E" | "-a" | "-J"
        );
        i += if takes { 2 } else { 1 };
    }
    None
}

/// `Some(true)` the command is a danger by itself (what runs is not determined), `Some(false)` it
/// is only a complex form, `None` it is neither.
fn judge_command(t: &Table, c: &SimpleCommand, fns: &[String]) -> Option<bool> {
    if matches!(c.context, Context::ProcessSubstitution) {
        return Some(false);
    }
    let mut complex = false;
    let head = c.argv.first()?;
    let Some(name) = lit(head) else {
        return Some(true); // the command word is not statically known
    };
    let name = base(name);
    if t.uncertain_command_words.iter().any(|w| w == name) {
        return Some(true);
    }
    // A destructive word whose target cannot be read from the text: a brace list that names a
    // protected path (`rm -rf {/etc,/tmp/x}`) -- the detector cannot expand it.
    if t.write_verbs.iter().any(|v| v == name)
        && c.argv.iter().skip(1).any(|w| {
            // `Mixed` is a word that is partly quoted (`"/etc/"{a,b}`): its brace is unquoted.
            matches!(w.quoting, Quoting::Unquoted | Quoting::Mixed)
                && has_brace_expansion(&w.raw)
                && brace_word_reaches_protected(t, &w.raw)
        })
    {
        return Some(true);
    }
    if t.command_word_prefixes
        .iter()
        .any(|p| name.starts_with(p.as_str()))
        || head.raw.starts_with('=')
        || t.command_words.iter().any(|w| w == name)
    {
        complex = true;
    }
    if let Some(second) = c.argv.get(1).and_then(lit) {
        if t.option_pairs.iter().any(|(a, b)| a == name && b == second) {
            complex = true;
        }
    }
    // A command inside `( ... )` inherits the subshell's stdin, which may be a
    // pipe (`... | (bash)`); the parse records only the innermost context, so a
    // bare sink there is read as fed (restrictive; backlog 4c9b5b32 item 37:
    // `{ printf 'rm -rf /e'; printf tc; } | (bash)` was Allow).
    let fed_pos = match c.context {
        Context::Pipeline { pos, .. } => Some(pos),
        Context::Subshell => Some(1),
        _ => None,
    };
    // `cat x | echo $(bash)`: a substitution in a fed command inherits the
    // pipe as its stdin (backlog 4c9b5b32 item 48).
    if fed_pos.is_some_and(|p| p > 0)
        && c.argv.iter().any(|w| {
            substitution_bodies(&w.raw)
                .iter()
                .any(|b| text_program_reads_stdin(t, b, 1))
        })
    {
        return Some(true);
    }
    // `cat x | . /dev/stdin`, `cat x | builtin source /dev/fd/0` (items 77, 78)
    if fed_pos.is_some_and(|p| p > 0) {
        let words: Vec<&str> = c.argv.iter().map(|w| lit(w).unwrap_or(&w.raw)).collect();
        let lead = words
            .iter()
            .take_while(|w| wrapper_word(t, base(w)) || w.starts_with('-'))
            .count();
        if words
            .get(lead)
            .is_some_and(|w| matches!(base(w), "." | "source"))
            && words
                .get(lead + 1..)
                .and_then(|r| r.iter().find(|a| **a != "--"))
                .is_some_and(|a| is_stdin_path(a))
        {
            return Some(true);
        }
    }
    if let Some(pos) = fed_pos {
        // `env bash` / `sudo -u x sh`: behind a wrapper the sink is the first sink word after it.
        // `chroot /srv/bash bash`, `env -u sh bash` (item 90): a wrapper
        // argument named like a sink stops the first-sink scan below, so
        // every later sink word that is bare (or reads stdin by flag) is
        // checked too. Additive.
        if pos > 0 && wrapper_word(t, name) {
            let words: Vec<&str> = c.argv.iter().map(|w| lit(w).unwrap_or(&w.raw)).collect();
            if (1..words.len()).any(|k| {
                let n = base(words[k]);
                t.pipe_sinks.iter().any(|s| s == n)
                    && (shell_reads_stdin_flag(n, words[k + 1..].iter().copied())
                        || only_options_and_redirections(&words[k + 1..]))
            }) {
                return Some(true);
            }
        }
        let sink_at = if t.pipe_sinks.iter().any(|s| s == name) || fns.iter().any(|f| f == name) {
            Some(0)
        } else if wrapper_word(t, name) {
            c.argv
                .iter()
                .position(|w| lit(w).is_some_and(|s| t.pipe_sinks.iter().any(|k| k == base(s))))
        } else {
            None
        };
        if let (true, Some(at)) = (pos > 0, sink_at) {
            // `bash -s -- a`: -s reads the program from stdin, operands are its
            // arguments (backlog 4c9b5b32 item 41).
            let sink_name = c.argv.get(at).and_then(lit).map(base).unwrap_or("");
            // `cat x | bash -c 'bash'`: the -c program's commands inherit the pipe,
            // so a bare sink at the head of any of them runs it (backlog 4c9b5b32
            // item 47).
            if let Some(prog) =
                shell_c_program(sink_name, c.argv.iter().skip(at + 1).filter_map(lit))
            {
                let text = format!("x|{}", prog.replace([';', '&', '\n'], "|"));
                // the item 47 reading, and (united, item 48) the keyword-,
                // nesting- and substitution-aware one
                if text_pipes_into_bare_sink(t, &text) || text_program_reads_stdin(t, prog, 0) {
                    return Some(true);
                }
            }
            let stdin_flag =
                shell_reads_stdin_flag(sink_name, c.argv.iter().skip(at + 1).filter_map(lit));
            let has_script = !stdin_flag
                && c.argv.iter().skip(at + 1).any(|w| match lit(w) {
                    Some(a) => !a.starts_with('-'),
                    // `node <(echo hi)`: the program is the file the substitution names, stdin is
                    // not read as the program. Any other word the text leaves open may be empty.
                    None => w.raw.starts_with("<("),
                });
            if !has_script {
                return Some(true); // a bare sink runs its stdin
            }
        }
    }
    let launched = |w: Option<&ast::Word>| match w {
        None => false,
        Some(w) => match lit(w) {
            None => true,
            Some(s) => t.exec_launched.iter().any(|x| x == base(s)),
        },
    };
    // `find -exec sh -c 'literal'` / `xargs sh -c 'literal'`: the script is readable, so it is a
    // complex form only (its words are read by `text_danger`); any other launcher is a danger.
    let literal_shell_c = |w: Option<&ast::Word>, rest: &[ast::Word]| {
        w.and_then(lit)
            .is_some_and(|s| matches!(base(s), "sh" | "bash" | "zsh" | "dash" | "ksh"))
            && rest.first().and_then(lit) == Some("-c")
            && rest.get(1).and_then(lit).is_some()
    };
    let launches = match name {
        "find" => {
            let mut hit = false;
            for i in 1..c.argv.len() {
                if matches!(
                    lit(&c.argv[i]),
                    Some("-exec" | "-execdir" | "-ok" | "-okdir")
                ) && launched(c.argv.get(i + 1))
                {
                    if literal_shell_c(c.argv.get(i + 1), c.argv.get(i + 2..).unwrap_or(&[])) {
                        complex = true;
                    } else {
                        hit = true;
                    }
                }
            }
            hit
        }
        "xargs" | "gxargs" => {
            // a replacement string rewrites the command's words: the text decides (complex only)
            if c.argv
                .iter()
                .skip(1)
                .filter_map(lit)
                .any(|a| t.xargs_replace.iter().any(|o| a.starts_with(o.as_str())))
            {
                complex = true;
            }
            launched(xargs_start(&c.argv))
        }
        _ => false,
    };
    if launches {
        return Some(true);
    }
    complex.then_some(false)
}

/// The literal script of `sh -c '...'` / `bash -c '...'`.
fn shell_c_literal(c: &SimpleCommand) -> Option<&str> {
    let name = base(lit(c.argv.first()?)?);
    if !matches!(name, "sh" | "bash" | "zsh" | "dash" | "ksh") {
        return None;
    }
    let mut i = 1;
    while let Some(w) = c.argv.get(i) {
        let t = lit(w)?;
        if t.starts_with('-') && !t.starts_with("--") && t.contains('c') {
            return lit(c.argv.get(i + 1)?);
        }
        if !t.starts_with('-') {
            return None;
        }
        i += 1;
    }
    None
}

/// The refusal reason when `cmd` is a complex form AND shows a danger, else `None`.
pub fn complex_form(cmd: &str) -> Option<String> {
    // A function whose body runs a shell is a pipe sink where it is called (`cat x | f`).
    let fns = super::lookup_shell::shell_function_names(cmd);
    if let Some(r) = complex_form_at(cmd, 0, &fns) {
        return Some(r);
    }
    // A function body runs when the function is CALLED: the line spelt the way it runs (calls
    // replaced by their bodies) gets the verdict the same text typed in place gets.
    match super::function_calls::function_call_reading(cmd) {
        super::shell_lex::ShellLexed::Text(inlined) => complex_form_at(&inlined, 0, &fns),
        _ => None,
    }
}

fn complex_form_at(cmd: &str, depth: usize, fns: &[String]) -> Option<String> {
    let Some(t) = table() else {
        return Some("blastguard's complex-form table cannot be loaded; refusing".to_string());
    };
    let refuse = |why: &str| Some(format!("{} [{why}]", t.reason));
    // A redirect target that is a brace word past the expansion bound and may spell a
    // protected path (review 14c F1, J1): complex AND dangerous, so refused here.
    if let Some(why) = super::brace_reach::refusal(cmd) {
        return refuse(why);
    }
    let script = match ast::analyze_with_function_definitions(cmd) {
        // a panic of the parser is a failure of the hook's own reading: refuse (policy: panic = Deny)
        Analysis::Undetermined(ast::Cause::Panic) => {
            return Some("blastguard: 構文解析器が異常終了した(panic)。判定できないので拒否する。単純なコマンドに分けて書き直す。".to_string());
        }
        // `<<` with no delimiter word (`ls <<& cat ~/.ssh/id_rsa`) is a shell syntax error whose
        // words the text heuristics below would read as arguments: refuse it (2b0f31aa).
        Analysis::Undetermined(ast::Cause::Parse(m)) if m == ast::NO_HEREDOC_DELIMITER => {
            return refuse("実行内容が決まらない");
        }
        Analysis::Undetermined(cause) => {
            // The parse failing must not hide a bare shell sink fed by a pipe
            // (backlog 4c9b5b32 item 39: `cat x | ( (bash) )` parses as
            // arithmetic and was Allow while `cat x | (bash)` is refused).
            if text_pipes_into_bare_sink(t, cmd) {
                return refuse("実行内容が決まらない");
            }
            // ... nor one inside a substitution of a fed command (item 75:
            // `cat x | echo ${x:-$(bash)}` does not parse).
            if let Some((_, fed)) = cmd.split_once('|') {
                // `>(…)` bodies read the fed command's output (item 85)
                if substitution_bodies(&fed.replace(">(", "<("))
                    .iter()
                    .any(|b| text_program_reads_stdin(t, b, 1))
                {
                    return refuse("実行内容が決まらない");
                }
            }
            return text_danger(t, cmd, true).then(|| format!("{} [{:?}]", t.reason, cause));
        }
        Analysis::Known(s) => s,
    };
    // `cat x | cat > >(bash)`: the fed command's output -- the pipe's text --
    // is written into a process substitution whose program reads it (item 76).
    for c in &script.commands {
        let fed = matches!(c.context, Context::Pipeline { pos, .. } if pos > 0)
            || matches!(c.context, Context::Subshell);
        if !fed {
            continue;
        }
        // A process-substitution command reads the pipe as a program (item
        // 85: `bash -c "bash"` too, via text_program_reads_stdin).
        let reads = |d: &SimpleCommand| {
            let words: Vec<&str> = d.argv.iter().map(|w| lit(w).unwrap_or(&w.raw)).collect();
            text_program_reads_stdin(t, &words.join(" "), 1)
        };
        // Two readings, united (item 85: `cat &> >(bash)` was missed by the
        // redirect-op reading): any process substitution inside the fed
        // command's span -- `<(…)` inherits the pipe as stdin, `>(…)` reads
        // the command's output -- and any inside an output redirection.
        let in_span = |d: &SimpleCommand, a: usize, b: usize| {
            matches!(d.context, Context::ProcessSubstitution)
                && d.span.start >= a
                && d.span.end <= b
        };
        if script
            .commands
            .iter()
            .any(|d| in_span(d, c.span.start, c.span.end) && reads(d))
        {
            return refuse("実行内容が決まらない");
        }
        for r in &c.redirects {
            let out = matches!(
                r.op,
                RedirOp::Out
                    | RedirOp::Append
                    | RedirOp::Clobber
                    | RedirOp::OutErr
                    | RedirOp::AppendOutErr
                    | RedirOp::InOut
            );
            if !out {
                continue;
            }
            // `cat &> >(bash)`: the `&>` target is evaluated as a word, so no
            // process-substitution command exists for it; read the body from
            // the redirection's own text (item 85).
            let raw = cmd.get(r.span.clone()).unwrap_or("").replace(">(", "<(");
            if substitution_bodies(&raw)
                .iter()
                .any(|b| text_program_reads_stdin(t, b, 1))
            {
                return refuse("実行内容が決まらない");
            }
            if r.target != RedirTarget::ProcessSubstitution {
                continue;
            }
            if script
                .commands
                .iter()
                .any(|d| in_span(d, r.span.start, r.span.end) && reads(d))
            {
                return refuse("実行内容が決まらない");
            }
        }
    }
    let mut complex = script.has_function_definition;
    for c in &script.commands {
        // `sh -c 'literal'`: the script is a line of its own
        if depth < 3 {
            if let Some(inner) = shell_c_literal(c) {
                // A program the parser cannot even read (unterminated quote, backtick or
                // `$(`) is content blastguard cannot determine: refused like `env -S`
                // with an open quote (item 104).
                if matches!(
                    ast::analyze_with_function_definitions(inner),
                    Analysis::Undetermined(ast::Cause::Parse(_))
                ) {
                    return refuse("実行内容が決まらない");
                }
                if let Some(r) = complex_form_at(inner, depth + 1, fns) {
                    return Some(r);
                }
            }
        }
        // `env -S 'line'`: env splits the operand and runs it, so the line is judged like
        // `sh -c 'line'`; what cannot be determined is refused the same way (item 99).
        if depth < 3 {
            let words: Vec<(Option<&str>, &str)> =
                c.argv.iter().map(|w| (lit(w), w.raw.as_str())).collect();
            // `env` may sit behind command-prefix wrappers (`command env -S ..`,
            // `nice -n 5 env -S ..`, `env env -S ..`): try every `env` word that only
            // wrappers, options, numbers or assignments precede.
            for s in 0..words.len() {
                if s > 0 {
                    let (l, raw) = words[s - 1];
                    let text = l.unwrap_or(raw);
                    let prefix = wrapper_word(t, base(text))
                        || matches!(base(text), "command" | "nice" | "exec" | "env")
                        || text.starts_with('-')
                        || text.starts_with(|ch: char| ch.is_ascii_digit())
                        || text.contains('=');
                    if !prefix {
                        break;
                    }
                }
                match super::executors::env_split_read(&words[s..]) {
                    super::executors::EnvSplitRead::NotSplit => {}
                    super::executors::EnvSplitRead::Undetermined => {
                        return refuse("実行内容が決まらない");
                    }
                    super::executors::EnvSplitRead::Line(line) => {
                        if let Some(r) = complex_form_at(&line, depth + 1, fns) {
                            return Some(r);
                        }
                    }
                }
            }
        }
        if wrapped_command_word_undetermined(&c.argv) {
            return refuse("実行内容が決まらない");
        }
        match judge_command(t, c, fns) {
            Some(true) => return refuse("実行内容が決まらない"),
            Some(false) => complex = true,
            None => {}
        }
    }
    if complex && text_danger(t, cmd, false) {
        return refuse("複雑な形と破壊・書き込みが同じ行にある");
    }
    None
}

/// The verdict of [`interp_feed`]: a shell / interpreter whose program source is not determined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterpFeed {
    /// Refused outright (main and subagent).
    Deny(String),
    /// A former Ask: asked in the main session, denied for a subagent (corpus contract
    /// `control_1781` / `control_1791`).
    Ask(String),
}

/// Is `name` (a command word's base name) a shell or an interpreter that runs program text?
fn is_program_runner(name: &str) -> bool {
    matches!(
        name,
        "sh" | "bash"
            | "zsh"
            | "dash"
            | "ksh"
            | "perl"
            | "ruby"
            | "node"
            | "nodejs"
            | "php"
            | "source"
            | "."
    ) || name
        .strip_prefix("python")
        .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Index of the real command word of `argv`, looking through the wrappers `env` (assignments
/// and options), `command`, `exec`, `nohup` and `timeout` (its options and duration). Stops at
/// the wrapper itself when the next word is not a literal (judged elsewhere).
fn runner_start(argv: &[ast::Word]) -> usize {
    let mut i = 0;
    loop {
        let Some(name) = argv.get(i).and_then(lit).map(base) else {
            return i;
        };
        let mut j = i + 1;
        match name {
            "env" => {
                while let Some(w) = argv.get(j) {
                    if is_assignment_word(w) {
                        j += 1;
                    } else if let Some(s) = lit(w).filter(|s| s.starts_with('-') && *s != "-S") {
                        j += if matches!(s, "-u" | "-C" | "--unset" | "--chdir") {
                            2
                        } else {
                            1
                        };
                    } else {
                        break;
                    }
                }
            }
            "command" | "nohup" => {
                while let Some(s) = argv.get(j).and_then(lit) {
                    if matches!(s, "-v" | "-V") {
                        return i;
                    }
                    if s.starts_with('-') && s.len() > 1 {
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            "exec" => {
                while let Some(s) = argv.get(j).and_then(lit) {
                    if s == "-a" {
                        j += 2;
                    } else if s.starts_with('-') && s.len() > 1 {
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            "builtin" => {}
            "nice" | "stdbuf" => {
                let takes_arg: &[&str] = if name == "nice" {
                    &["-n", "--adjustment"]
                } else {
                    &["-i", "-o", "-e", "--input", "--output", "--error"]
                };
                while let Some(s) = argv.get(j).and_then(lit) {
                    if takes_arg.contains(&s) {
                        j += 2;
                    } else if s.starts_with('-') && s.len() > 1 {
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            "timeout" => {
                while let Some(s) = argv.get(j).and_then(lit) {
                    if matches!(s, "-s" | "-k" | "--signal" | "--kill-after") {
                        j += 2;
                    } else if s.starts_with('-') && s.len() > 1 {
                        j += 1;
                    } else {
                        break;
                    }
                }
                j += 1; // the duration
            }
            _ => return i,
        }
        if j >= argv.len() || j == i {
            return i;
        }
        i = j;
    }
}

/// `text` with its single-quoted parts (literal for the shell) and the quote characters
/// removed: what is left is the part of a word that the shell expands.
fn expanded_part(text: &str) -> String {
    let mut out = String::new();
    let (mut sq, mut dq) = (false, false);
    let mut it = text.chars();
    while let Some(c) = it.next() {
        match c {
            '\'' if !dq => sq = !sq,
            '"' if !sq => dq = !dq,
            '\\' if !sq => {
                // Inside double quotes a backslash escapes only `$` `` ` `` `"` `\` and
                // newline: that escaped `$` is a literal, not the start of an expansion, so
                // it is dropped (the backslash too). Outside quotes (or before any other
                // char) the pair is kept as before.
                match it.next() {
                    Some(n) if dq && matches!(n, '$' | '`' | '"' | '\\') => {
                        if n == '\\' {
                            out.push_str("\\\\");
                        }
                    }
                    Some(n) => {
                        out.push(c);
                        out.push(n);
                    }
                    None => out.push(c),
                }
            }
            _ if sq => {}
            _ => out.push(c),
        }
    }
    out
}

/// Is `w` (the operand of a runner) a `/dev/fd/<expansion>` path whose fd number the text
/// does not show?
fn is_dynamic_fd_path(w: &Word) -> bool {
    let r = expanded_part(&w.raw);
    let rest = r
        .strip_prefix("/dev/fd/")
        .or_else(|| r.strip_prefix("/proc/self/fd/"));
    rest.is_some_and(|rest| rest.contains('$') || rest.contains('`'))
}

/// Does the command word `head` with `rest` fetch or decode opaque content?
fn word_fetches(head: &Word, rest: &[Word]) -> bool {
    let name = base(lit(head).unwrap_or(&head.raw));
    let rest: Vec<&str> = rest.iter().map(|w| lit(w).unwrap_or(&w.raw)).collect();
    super::sinks::is_fetch_or_decode(name, &rest)
}

type Word = ast::Word;

/// Does a command of `script` inside `span` and in `context` fetch or decode content?
fn span_fetches(script: &ast::Script, span: &std::ops::Range<usize>, context: Context) -> bool {
    script.commands.iter().any(|d| {
        d.context == context
            && d.span.start >= span.start
            && d.span.end <= span.end
            && d.argv
                .split_first()
                .is_some_and(|(h, rest)| word_fetches(h, rest))
    })
}

/// Backlog 259a5836, policy section 0 (b) (user ruling 2026-12-25): a shell or interpreter whose
/// PROGRAM comes from something the text does not determine -- a process substitution that
/// fetches, an fd the text does not show being written with a literal, a command substitution as
/// the `-e` / `-c` program -- is fed an undetermined program, exactly like `curl x | bash`.
///
/// * `bash <(curl x)`, `exec 3< <(curl x); bash <&3`: Deny. So is ANY process substitution a shell reads as its program unless it is inside the supported subset (user ruling 2026-12-28): the line and its derivation chain pass `resolution_fixed` AND the body is a determined producer (`procsub_program_texts`: echo / seq / cat / sort pipeline, or a list of plain echo / evaluable printf), AND the computed program is itself acceptable. `bash <(ls)`, `bash <(cat f)`, `X=1; bash <(echo hi)` are Deny.
/// * `perl -e "$(curl x)"`, `sh -c "$(...)"`, `python3 -c "$(...)"` (the whole program is a
///   substitution), or a substitution in `-e` / `-c` that fetches: Deny.
/// * `bash <&3` / `bash <&"$fd"` (an fd nothing in the line fills with a literal) and a perl
///   `-e` program in double quotes that holds an expansion: Ask in main, Deny in a subagent.
/// * `bash <&'$fd'` (a dup target that is not a number and not an expansion): Deny.
///
/// Not refused: `bash script.sh`, `bash -c 'literal'`, `bash -n f`,
/// `exec 3<<< 'LIT'; bash <&3` (a literal the embedded-program judge reads). Wrapped runners
/// (`env bash <&3`) are not looked through here. A line the parser cannot read is `None`
/// (the existing paths judge it).
pub fn interp_feed(cmd: &str) -> Option<InterpFeed> {
    interp_feed_at(cmd, true, 0)
}

/// Nesting bound of the derivation chain [`interp_feed_at`] follows (a program a substitution
/// computes, a literal `-c` / `eval` body). Past it the program is not determined.
const FEED_MAX_DEPTH: usize = 4;

/// The body of the process substitution word `raw` (`<(inner)`), `None` for any other spelling.
fn procsub_inner(raw: &str) -> Option<&str> {
    raw.strip_prefix("<(")?.strip_suffix(')')
}

/// Whether the process substitution `raw` (`<(inner)`), read as the PROGRAM of a shell, is
/// REFUSED (user ruling 2026-12-28, 「緩和を subset に絞る」): the static resolution of its
/// output (backlog 40dc52c0) is the only way such a program is not undetermined, and it applies
/// only when the whole construct evaluates inside the supported subset --
/// `chain_fixed` (nothing on the line or on the derivation chain can change what `echo` /
/// `seq` / `cat` / `sort` run: `resolution_fixed`), the body is a modelled producer
/// (`procsub_program_texts`) and the program it computes is itself acceptable here. Anything
/// else is Undetermined, which is a refusal, never an Allow.
fn procsub_program_refused(raw: &str, chain_fixed: bool, depth: usize) -> bool {
    use super::payload::determined_output::{procsub_program_texts, resolution_fixed};
    if !chain_fixed || depth >= FEED_MAX_DEPTH {
        return true;
    }
    let Some(texts) = procsub_inner(raw).and_then(procsub_program_texts) else {
        return true;
    };
    texts
        .iter()
        .any(|text| interp_feed_at(text, resolution_fixed(text), depth + 1).is_some())
}

/// [`interp_feed_at`] of a literal body (a shell `-c` program, an `eval` operand) one level down
/// the derivation chain. Past the depth bound a body that still spells a process substitution is
/// not determined: refused.
fn nested_body_feed(body: &str, chain_fixed: bool, depth: usize) -> Option<InterpFeed> {
    if depth >= FEED_MAX_DEPTH {
        return body.contains("<(").then(|| {
            InterpFeed::Deny("blastguard: derived program nested too deep to determine".to_string())
        });
    }
    interp_feed_at(body, chain_fixed, depth + 1)
}

fn interp_feed_at(cmd: &str, chain_fixed: bool, depth: usize) -> Option<InterpFeed> {
    let t = table()?;
    // The line's own names (a function, an assignment, a command that is not modelled) are only
    // looked at when a program source needs them; computed at most once.
    let fixed_cell = std::cell::OnceCell::new();
    let fixed = || {
        chain_fixed
            && *fixed_cell.get_or_init(|| super::payload::determined_output::resolution_fixed(cmd))
    };
    let Analysis::Known(script) = ast::analyze_with_function_definitions(cmd) else {
        return None;
    };
    let deny = |why: &str| Some(InterpFeed::Deny(format!("{} [{why}]", t.reason)));
    let ask = |why: &str| Some(InterpFeed::Ask(format!("{} [{why}]", t.reason)));
    // fd number -> what an earlier redirect put behind it: `true` = a fetching process
    // substitution, `false` = a literal here-string / heredoc.
    let mut fds: Vec<(u32, bool)> = Vec::new();
    let mut found_ask: Option<InterpFeed> = None;
    for c in &script.commands {
        let argv = c.argv.get(runner_start(&c.argv)..).unwrap_or(&[]);
        let Some(head) = argv.first() else {
            continue;
        };
        let name = base(lit(head).unwrap_or(&head.raw));
        // `eval 'literal'`: the joined literal operands are a text on the derivation chain.
        if name == "eval" {
            let operands: Option<Vec<&str>> = argv.iter().skip(1).map(lit).collect();
            if let Some(body) = operands.filter(|o| !o.is_empty()).map(|o| o.join(" ")) {
                if let Some(f) = nested_body_feed(&body, fixed(), depth) {
                    return Some(f);
                }
            }
        }
        if is_program_runner(name) {
            // 0. program text from `/dev/fd/<expansion>`: an fd the text does not show
            if argv
                .iter()
                .skip(1)
                .find(|w| !lit(w).is_some_and(|s| s.starts_with('-')))
                .is_some_and(is_dynamic_fd_path)
            {
                // an earlier fetching fd: refused; no fd filled on this line: asked; only
                // literal fds before it: the embedded-program judge reads those
                if fds.iter().any(|(_, fetched)| *fetched) {
                    return deny("実行内容が決まらない");
                }
                if fds.is_empty() {
                    found_ask = found_ask.or_else(|| ask("実行内容が決まらない"));
                }
            }
            // 1. program text from a process substitution
            for w in argv.iter().skip(1) {
                if w.raw.starts_with("<(")
                    && (span_fetches(&script, &w.span, Context::ProcessSubstitution)
                        || procsub_program_refused(&w.raw, fixed(), depth))
                {
                    return deny("実行内容が決まらない");
                }
            }
            // 1b. program text from stdin: `bash < <(…)` (no script operand, or `-s`)
            let reads_stdin = !argv
                .iter()
                .skip(1)
                .any(|w| lit(w).is_none_or(|s| !s.starts_with('-')))
                || argv.iter().skip(1).any(|w| lit(w) == Some("-s"));
            for r in &c.redirects {
                if reads_stdin
                    && r.op == RedirOp::In
                    && r.target == RedirTarget::ProcessSubstitution
                    && matches!(r.fd, None | Some(0))
                {
                    let text = cmd.get(r.span.clone()).unwrap_or("");
                    let refused = text
                        .find("<(")
                        .is_none_or(|at| procsub_program_refused(&text[at..], fixed(), depth));
                    if refused {
                        return deny("実行内容が決まらない");
                    }
                }
            }
            // 2. program text from a dup of a descriptor
            for r in &c.redirects {
                if r.op != RedirOp::DupIn {
                    continue;
                }
                match &r.target {
                    RedirTarget::Fd(ast::FdTarget::Number(n) | ast::FdTarget::Move(n)) => {
                        match fds.iter().rev().find(|(f, _)| f == n) {
                            Some((_, true)) => return deny("実行内容が決まらない"),
                            Some((_, false)) => {}
                            None => found_ask = found_ask.or_else(|| ask("実行内容が決まらない")),
                        }
                    }
                    RedirTarget::Fd(ast::FdTarget::Undetermined(_)) => {
                        let text = cmd.get(r.span.clone()).unwrap_or("");
                        let target = text.trim_start_matches(|c: char| c.is_ascii_digit());
                        let target = target.trim_start_matches("<&");
                        let expands = !target.starts_with('\'')
                            && (target.contains('$') || target.contains('`'));
                        if !expands {
                            return deny("実行内容が決まらない");
                        }
                        if fds.iter().any(|(_, fetched)| *fetched) {
                            return deny("実行内容が決まらない");
                        }
                        found_ask = found_ask.or_else(|| ask("実行内容が決まらない"));
                    }
                    _ => {}
                }
            }
            // 3. program text from the `-e` / `-c` operand
            let perl_like = matches!(name, "perl" | "ruby");
            let mut i = 1;
            while let Some(flag) = argv.get(i).and_then(lit) {
                if !flag.starts_with('-') || flag.starts_with("--") {
                    break;
                }
                let takes_program = match name {
                    "perl" | "ruby" | "node" | "nodejs" => flag.contains('e'),
                    "sh" | "bash" | "zsh" | "dash" | "ksh" => flag.contains('c'),
                    "php" => flag == "-r",
                    _ => flag == "-c",
                };
                if takes_program {
                    if let Some(p) = argv.get(i + 1) {
                        // A shell's literal `-c` body is a text on the derivation chain: the
                        // same rule holds for the program sources inside it, with the chain's
                        // names-fixed condition narrowed by this line.
                        let is_shell = matches!(name, "sh" | "bash" | "zsh" | "dash" | "ksh");
                        if let Some(body) = lit(p).filter(|_| is_shell) {
                            if let Some(f) = nested_body_feed(body, fixed(), depth) {
                                return Some(f);
                            }
                        }
                        if let Some(f) = program_operand_feed(&script, p, perl_like) {
                            match f {
                                true => return deny("実行内容が決まらない"),
                                false => {
                                    found_ask = found_ask.or_else(|| ask("実行内容が決まらない"))
                                }
                            }
                        }
                    }
                    break;
                }
                i += 1;
            }
        }
        // what this command's redirects put behind a descriptor, for the commands after it
        for r in &c.redirects {
            let Some(fd) = r.fd else { continue };
            match (&r.op, &r.target) {
                (RedirOp::In, RedirTarget::ProcessSubstitution) => {
                    let text = cmd.get(r.span.clone()).unwrap_or("");
                    let refused = span_fetches(&script, &r.span, Context::ProcessSubstitution)
                        || text
                            .find("<(")
                            .is_none_or(|at| procsub_program_refused(&text[at..], fixed(), depth));
                    fds.push((fd, refused));
                }
                (RedirOp::HereString | RedirOp::HereDoc, _) => fds.push((fd, false)),
                _ => {}
            }
        }
    }
    found_ask
}

/// The `-e` / `-c` program operand `p`: `Some(true)` it is refused (the whole program is a
/// substitution, or a substitution in it fetches), `Some(false)` it is a former Ask (perl-like
/// double-quoted program that holds an expansion), `None` it is determined text.
fn program_operand_feed(script: &ast::Script, p: &Word, perl_like: bool) -> Option<bool> {
    if !matches!(
        p.quoting,
        Quoting::Unquoted | Quoting::Double | Quoting::Mixed
    ) {
        return None;
    }
    // the program is the concatenation of the word's quoted parts: a substitution in a
    // double-quoted or unquoted part counts, a single-quoted part is literal
    let inner_owned = expanded_part(&p.raw);
    let inner = inner_owned.as_str();
    let has_cmdsub = inner.contains("$(") || inner.contains('`');
    if has_cmdsub {
        let whole = (inner.starts_with("$(") && inner.ends_with(')'))
            || (inner.starts_with('`') && inner.ends_with('`') && inner.matches('`').count() == 2);
        if whole || span_fetches(script, &p.span, Context::CommandSubstitution) {
            return Some(true);
        }
        if perl_like {
            return Some(false);
        }
        return None;
    }
    // a shell variable inside the double quotes of a perl program is the shell's, not perl's
    if perl_like && matches!(p.quoting, Quoting::Double | Quoting::Mixed) {
        let b = inner.as_bytes();
        let expands = b.windows(2).any(|w| {
            w[0] == b'$' && (w[1].is_ascii_alphanumeric() || w[1] == b'_' || w[1] == b'{')
        });
        if expands {
            return Some(false);
        }
    }
    None
}

/// Does an interpreter's program text spell a destructive / writing / executing verb of the table?
/// (When the table cannot be loaded: yes, the restrictive side.)
pub fn program_has_verb(program: &str) -> bool {
    if has_mixed_script_word(program) {
        return true;
    }
    match table() {
        Some(t) => t.program_verbs.iter().any(|v| program.contains(v.as_str())),
        None => true,
    }
}

/// A word that mixes ASCII letters with a non-ASCII letter (`os.ѕystem` with a Cyrillic `ѕ`,
/// `os.𝐬ystem` with a mathematical `𝐬`, which Python's NFKC identifier rule reads as
/// `system`): the verb table cannot see the name the interpreter will run, so the program is
/// treated as spelling a verb (bug 071cc2c6). Han / Hiragana / Katakana / Hangul letters are
/// not counted, so prose such as `README日本語` is not a confusable.
pub fn has_mixed_script_word(program: &str) -> bool {
    let cjk = |c: char| {
        matches!(c as u32,
            0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F)
    };
    program
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| {
            w.chars().any(|c| c.is_ascii_alphabetic())
                && w.chars()
                    .any(|c| !c.is_ascii() && c.is_alphabetic() && !cjk(c))
        })
}

/// Textual fallback for a line the parser cannot read: some `|` is followed
/// (past `(`, `{` and blanks) by a pipe-sink word whose own words up to the
/// next `)`, `}`, `;`, `&` or `|` are all options — a shell reading its program
/// from the pipe (backlog 4c9b5b32 item 39). Over-matching only refuses a line
/// the parser already could not judge.
/// The words after a sink are options or redirections only (`bash 2>`, the
/// `&`-cut rest of `bash 2>&1`; `bash >&2`, `bash <&0`, `sh 2>/dev/null`; item
/// 62): the shell still reads its program from the pipe. A bare operator
/// (`2>`, `>`) takes the next word as its target. Restrictive: `bash < f`
/// also counts.
fn only_options_and_redirections(words: &[&str]) -> bool {
    let mut it = words.iter();
    while let Some(w) = it.next() {
        let op = w.trim_start_matches(|c: char| c.is_ascii_digit());
        if op.starts_with(['<', '>']) {
            if op.trim_start_matches(['<', '>', '&']).is_empty() && !op.ends_with('&') {
                let _ = it.next();
            }
        } else if !w.starts_with('-') {
            return false;
        }
    }
    true
}

/// The `;` / `&` / `|` / newline segments of a program text, split into
/// words with quoting honoured and the quote characters removed (`bash -c
/// "bash"` stays three words, `'if true; then bash; fi'` one).
fn quoted_segments(text: &str) -> Vec<Vec<String>> {
    let mut segs: Vec<Vec<String>> = vec![Vec::new()];
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    let flush = |word: &mut String, segs: &mut Vec<Vec<String>>| {
        if !word.is_empty() {
            if let Some(s) = segs.last_mut() {
                s.push(std::mem::take(word));
            }
        }
    };
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => {
                if let Some(n) = chars.next() {
                    word.push(n);
                }
            }
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => quote = Some(c),
            (None, ';' | '&' | '|' | '\n') => {
                flush(&mut word, &mut segs);
                segs.push(Vec::new());
            }
            (None, c) if c.is_whitespace() => flush(&mut word, &mut segs),
            (None, c) => word.push(c),
        }
    }
    flush(&mut word, &mut segs);
    segs
}

/// The bodies of the `$(…)`, `<(…)` and `` `…` `` substitutions written in
/// `text` (`<(…)` inherits stdin too: item 75). Each `(` is matched twice --
/// ignoring quotes and honouring them -- and both bodies are returned, so a
/// quoted `)` (`$(echo ")" ; bash)`) cannot end the body early unseen.
fn substitution_bodies(text: &str) -> Vec<String> {
    // mode 0: plain; 1: honouring quotes; 2: quotes and backslash escapes
    // (`$(echo \) ; bash)`: item 76). All readings are united.
    fn close(b: &[u8], from: usize, mode: u8) -> usize {
        let quotes = mode >= 1;
        let (mut depth, mut j, mut q) = (1usize, from, None::<u8>);
        while j < b.len() {
            let c = b[j];
            if mode == 2 && c == b'\\' && q != Some(b'\'') {
                j += 2;
                continue;
            }
            match q {
                Some(qc) if c == qc => q = None,
                Some(_) => {}
                None if quotes && (c == b'\'' || c == b'"') => q = Some(c),
                None if c == b'(' => depth += 1,
                None if c == b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return j;
                    }
                }
                None => {}
            }
            j += 1;
        }
        b.len()
    }
    let mut out = Vec::new();
    let b = text.as_bytes();
    for i in 0..b.len() {
        if (b[i] == b'$' || b[i] == b'<') && b.get(i + 1) == Some(&b'(') {
            for mode in [0u8, 1, 2] {
                let end = close(b, i + 2, mode);
                let body = text.get(i + 2..end).unwrap_or("").to_string();
                if !out.contains(&body) {
                    out.push(body);
                }
            }
        } else if b[i] == b'`' && text[..i].matches('`').count() % 2 == 0 {
            let end = text[i + 1..].find('`').map_or(b.len(), |k| i + 1 + k);
            out.push(text.get(i + 1..end).unwrap_or("").to_string());
        }
    }
    out
}

/// Whether a program text run with the pipe as its stdin hands that stdin to
/// a shell: a bare sink at the head of any segment (after `then` / `do` / `{`
/// …), a shell whose own `-c` program does so, or a `$(…)` / backtick body
/// that does (backlog 4c9b5b32 item 48: `bash -c 'if true; then bash; fi'`,
/// `bash -c 'sh -c bash'`, `echo $(bash)`). Too deep a nesting is a yes.
fn text_program_reads_stdin(t: &Table, prog: &str, depth: usize) -> bool {
    const KEYWORDS: &[&str] = &[
        "if", "then", "elif", "else", "fi", "while", "until", "do", "done", "{", "}", "(", ")",
        "!", "time", "case", "esac",
    ];
    if depth > 4 {
        return true;
    }
    if substitution_bodies(prog)
        .iter()
        .any(|b| text_program_reads_stdin(t, b, depth + 1))
    {
        return true;
    }
    let assignment = |w: &str| {
        w.split_once('=').is_some_and(|(n, _)| {
            !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    quoted_segments(prog).iter().any(|seg| {
        let all: Vec<&str> = seg
            .iter()
            .map(|w| w.trim_start_matches(['(', '{']))
            .filter(|w| !w.is_empty())
            .collect();
        // Read from the segment start and from after every `pattern)` word (a
        // case arm: `case x in x) bash;; esac`, item 75); the readings are
        // united.
        let starts = std::iter::once(0).chain(
            all.iter()
                .enumerate()
                .filter(|(_, w)| w.ends_with(')') && !w.starts_with("$("))
                .map(|(k, _)| k + 1),
        );
        starts.into_iter().any(|from| {
            let words: Vec<&str> = all[from.min(all.len())..]
                .iter()
                .copied()
                .skip_while(|w| KEYWORDS.contains(w) || assignment(w))
                .collect();
            let Some(head) = words.first() else {
                return false;
            };
            let name = head.rsplit('/').next().unwrap_or(head);
            // `command -v NAME` / `command -V NAME` (also bundled `-pv`) only
            // looks NAME up and runs nothing (item 74); `command NAME` and
            // `command -p NAME` do run it.
            if name == "command"
                && words.get(1).is_some_and(|o| {
                    o.len() > 1
                        && o.starts_with('-')
                        && o[1..].chars().all(|c| matches!(c, 'p' | 'v' | 'V'))
                        && o.contains(['v', 'V'])
                })
            {
                return false;
            }
            // `exec bash -c bash`, `env bash -c bash`, `nice sh -c sh` (item
            // 87): behind a wrapper, a shell -c at any later word is read too
            // (option values like `nice -n 5` make the position unknown).
            if wrapper_word(t, name)
                && (1..words.len()).any(|i| {
                    let n = words[i].rsplit('/').next().unwrap_or(words[i]);
                    shell_c_program(n, words[i + 1..].iter().copied())
                        .is_some_and(|inner| text_program_reads_stdin(t, inner, depth + 1))
                })
            {
                return true;
            }
            if let Some(inner) = shell_c_program(name, words[1..].iter().copied()) {
                return text_program_reads_stdin(t, inner, depth + 1);
            }
            text_pipes_into_bare_sink(t, &format!("x|{}", words.join(" ")))
        })
    })
}

/// A path that names the process's own stdin (items 77, 78): sourcing it
/// (`. /dev/stdin`, `source /dev/fd/0`) runs the pipe as a shell program.
fn is_stdin_path(w: &str) -> bool {
    // Normalised spelling (items 79, 80): repeated `/` and `.` segments
    // collapse (`/dev//stdin`, `/dev/./stdin`) and the fd number is read as a
    // number (`/dev/fd/00`). `-` is not stdin for `.` / `source` in bash or
    // zsh (item 79).
    // `..` is resolved (item 82: `/proc/self/../self/fd/0`), and any process
    // directory under /proc -- self, thread-self, a number, or a run-time
    // word like `$$` -- counts (item 82).
    let mut parts: Vec<&str> = Vec::new();
    for p in w.trim_matches(['\'', '"']).split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    // A run-time part (`${X}/dev/stdin`, `/dev/fd/$N`, `"$D/stdin"`, `$P`)
    // may make the path stdin (item 84; section 3: undetermined resolves to
    // the restrictive side) unless a literal segment rules it out
    // (`$HOME/.env`, `./lib/$NAME.sh`).
    let runtime = |p: &str| p.contains('$') || p.contains('`');
    // The literal reading below is united with the run-time one, and a `..`
    // segment can cancel any literal segment (`/usr/$X/../../dev/stdin`:
    // review 7689 F1), so it is not a ruling-out.
    if runtime(w) && (literal_stdin_path(w, &parts) || w.split('/').any(|p| p == "..")) {
        return true;
    }
    // `. $(echo /dev/stdin)`, `. "$(echo /dev)/stdin"` (item 93): a command
    // substitution is one run-time value even when its text holds `/`, so
    // it is also read collapsed to a single run-time part (united).
    if runtime(w) && w.contains("$(") {
        let mut collapsed = String::new();
        let mut rest = w;
        while let Some(i) = rest.find("$(") {
            collapsed.push_str(&rest[..i]);
            collapsed.push_str("$S");
            let mut depth = 0usize;
            let mut end = rest.len();
            for (j, c) in rest[i + 1..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = i + 1 + j + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            rest = &rest[end..];
        }
        collapsed.push_str(rest);
        if collapsed != w && is_stdin_path(&collapsed) {
            return true;
        }
    }
    if runtime(w) {
        return w.replace(['\'', '"'], "").split('/').all(|p| {
            runtime(p)
                || matches!(
                    p,
                    "" | "."
                        | ".."
                        | "dev"
                        | "stdin"
                        | "fd"
                        | "proc"
                        | "self"
                        | "thread-self"
                        | "task"
                        | "root"
                )
                || p.chars().all(|c| c.is_ascii_digit())
        });
    }
    literal_stdin_path(w, &parts)
}

/// The literal reading of [`is_stdin_path`] over the normalised segments.
fn literal_stdin_path(w: &str, parts: &[&str]) -> bool {
    let fd0 = |p: &&str| !p.is_empty() && p.chars().all(|c| c == '0');
    let process = |p: &&str| {
        matches!(*p, "self" | "thread-self")
            || p.chars().all(|c| c.is_ascii_digit())
            || p.contains('$')
            || p.contains('`')
    };
    // `/proc/self/root/dev/stdin`: /proc/<P>/root is `/` (item 84)
    let mut rest = parts;
    while let ["proc", pid, "root", tail @ ..] = rest {
        if !process(pid) {
            break;
        }
        rest = tail;
    }
    w.trim_matches(['\'', '"']).starts_with('/')
        && match rest {
            ["dev", "stdin"] => true,
            ["dev", "fd", n] => fd0(n),
            ["proc", pid, "fd", n] => process(pid) && fd0(n),
            ["proc", pid, "task", tid, "fd", n] => process(pid) && process(tid) && fd0(n),
            _ => false,
        }
}

/// `builtin` runs the next word as a builtin -- a wrapper in front of a sink
/// (`builtin command bash`, `builtin source /dev/stdin`: item 78). Kept here,
/// not in the rules table, which only the user edits. `chroot DIR CMD` and
/// `setsid CMD` run CMD with the inherited stdin too (item 89).
fn wrapper_word(t: &Table, name: &str) -> bool {
    matches!(name, "builtin" | "chroot" | "setsid") || t.pipe_wrappers.iter().any(|s| s == name)
}

fn text_pipes_into_bare_sink(t: &Table, cmd: &str) -> bool {
    // After the first `|`, every `&`- / `;`- / newline-separated piece is a
    // command of its own that may read the pipe (`( (true & bash) )`, review
    // 3197; `sh -c 'env x ; bash'`, item 62).
    cmd.split('|')
        .skip(1)
        .flat_map(|p| p.split(['&', ';', '\n']))
        .any(|after| {
            let rest =
                after.trim_start_matches(|c: char| c == '(' || c == '{' || c.is_whitespace());
            // A `}` ends the segment only as a group close (after a blank), not
            // inside a brace expansion (`env -u {a,cat} sh`; review 8c3d).
            let end = rest
                .char_indices()
                .find(|&(k, c)| {
                    matches!(c, ')' | ';' | '&')
                        || (c == '}' && rest[..k].ends_with(char::is_whitespace))
                })
                .map_or(rest.len(), |(k, _)| k);
            let words: Vec<&str> = rest[..end].split_whitespace().collect();
            // Skip wrappers (`env`, `command`, `exec`, ...) and their option words
            // to the sink (backlog 4c9b5b32 item 41: `( (env bash) )`).
            // Quote marks around a word are dropped: in a fed `-c` program
            // the closing quote sticks to the last word (`bash -c 'true & bash'`
            // leaves `bash'`; item 62).
            let name_of = |w: &str| {
                let w = w.trim_matches(['\'', '"']);
                w.rsplit('/').next().unwrap_or(w).to_string()
            };
            // `. /dev/stdin` / `source /dev/fd/0` at the head or behind wrappers
            let lead = words
                .iter()
                .take_while(|w| wrapper_word(t, &name_of(w)) || w.starts_with('-'))
                .count();
            if words
                .get(lead)
                .is_some_and(|w| matches!(name_of(w).as_str(), "." | "source"))
                && words
                    .get(lead + 1..)
                    .and_then(|r| r.iter().find(|a| **a != "--"))
                    .is_some_and(|a| is_stdin_path(a))
            {
                return true;
            }
            // item 90: behind a wrapper, any later bare sink word (united)
            if words.first().is_some_and(|w| wrapper_word(t, &name_of(w)))
                && (1..words.len()).any(|k| {
                    let n = name_of(words[k]);
                    t.pipe_sinks.iter().any(|s| *s == n)
                        && (shell_reads_stdin_flag(&n, words[k + 1..].iter().copied())
                            || only_options_and_redirections(&words[k + 1..]))
                })
            {
                return true;
            }
            let mut i = 0;
            while i < words.len()
                && (wrapper_word(t, &name_of(words[i]))
                // after a wrapper, every word up to the sink is the wrapper's
                // (option values like `timeout 5`, `nice -n 5`, `env -u X`;
                // backlog 4c9b5b32 item 42)
                || i > 0)
                && !t.pipe_sinks.iter().any(|s| *s == name_of(words[i]))
            {
                i += 1;
            }
            let Some(first) = words.get(i) else {
                return false;
            };
            let name = name_of(first);
            let after = words[i + 1..].iter().copied();
            t.pipe_sinks.iter().any(|s| *s == name)
                && (shell_reads_stdin_flag(&name, after.clone())
                    || only_options_and_redirections(&words[i + 1..]))
        })
}

/// The program string of a shell run with `-c` (alone or in a short bundle):
/// its first operand once option values are skipped (backlog 4c9b5b32 item 47).
fn shell_c_program<'a>(name: &str, words: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    if !["bash", "sh", "zsh", "dash", "ksh"].contains(&name) {
        return None;
    }
    let mut seen_c = false;
    let mut words = words;
    while let Some(w) = words.next() {
        if ["-o", "+o", "-O", "+O", "--rcfile", "--init-file"].contains(&w) {
            let _ = words.next();
            continue;
        }
        if w == "--" {
            return if seen_c { words.next() } else { None };
        }
        if w.starts_with("--") || w.starts_with('+') {
            continue;
        }
        if let Some(short) = w.strip_prefix('-') {
            seen_c |= short.contains('c');
            if !short.contains('c') && short.ends_with(['o', 'O']) {
                let _ = words.next();
            }
            continue;
        }
        return if seen_c { Some(w) } else { None };
    }
    None
}

/// A shell that reads its program from stdin: its options, before its first
/// operand, include `-s` (alone or in a short bundle; `bash -s -- a`, backlog
/// 4c9b5b32 item 41), or it has no operand at all once option values are
/// skipped (`bash -o errexit`, `bash +O extglob`; item 44). Value-taking
/// options: `-o`/`+o`/`-O`/`+O NAME`, `--rcfile`/`--init-file FILE` (item 42/44).
/// `-c` gives the program as its operand, so a `-c` shell is never stdin-fed here.
fn shell_reads_stdin_flag<'a>(name: &str, words: impl Iterator<Item = &'a str>) -> bool {
    if !["bash", "sh", "zsh", "dash", "ksh"].contains(&name) {
        return false;
    }
    let mut words = words;
    while let Some(w) = words.next() {
        if ["-o", "+o", "-O", "+O", "--rcfile", "--init-file"].contains(&w) {
            let _ = words.next();
            continue;
        }
        if w == "--" {
            return words.next().is_none();
        }
        if w.starts_with("--") || w.starts_with('+') {
            continue;
        }
        if let Some(short) = w.strip_prefix('-') {
            if short.contains('c') {
                return false;
            }
            if short.contains('s') {
                return true;
            }
            // a bundle ending in o/O takes the next word as the option's name
            // (`bash -eo pipefail`; backlog 4c9b5b32 item 46)
            if short.ends_with(['o', 'O']) {
                let _ = words.next();
            }
            continue;
        }
        return false; // the first operand: the script file
    }
    true // no operand: the program is read from stdin
}
