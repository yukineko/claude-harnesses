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

use super::ast::{self, Analysis, Context, Quoting, SimpleCommand, Value};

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
    if let Some(pos) = fed_pos {
        // `env bash` / `sudo -u x sh`: behind a wrapper the sink is the first sink word after it.
        let sink_at = if t.pipe_sinks.iter().any(|s| s == name) || fns.iter().any(|f| f == name) {
            Some(0)
        } else if t.pipe_wrappers.iter().any(|s| s == name) {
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
                if text_pipes_into_bare_sink(t, &text) {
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
        Analysis::Undetermined(cause) => {
            // The parse failing must not hide a bare shell sink fed by a pipe
            // (backlog 4c9b5b32 item 39: `cat x | ( (bash) )` parses as
            // arithmetic and was Allow while `cat x | (bash)` is refused).
            if text_pipes_into_bare_sink(t, cmd) {
                return refuse("実行内容が決まらない");
            }
            return text_danger(t, cmd, true).then(|| format!("{} [{:?}]", t.reason, cause));
        }
        Analysis::Known(s) => s,
    };
    let mut complex = script.has_function_definition;
    for c in &script.commands {
        // `sh -c 'literal'`: the script is a line of its own
        if depth < 3 {
            if let Some(inner) = shell_c_literal(c) {
                if let Some(r) = complex_form_at(inner, depth + 1, fns) {
                    return Some(r);
                }
            }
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

/// How a wrapper's option word is read: `Some(true)` it takes the next word as
/// its value (`nice -n 5`, `env -u X`, `timeout -s KILL`), `Some(false)` it
/// stands alone (`env -i`, `timeout --foreground`, `--signal=KILL`, `nice -10`,
/// `stdbuf -oL`), `None` UNKNOWN -- a bundle (`env -iu X`), an option whose
/// value is itself a command (`env -S`), an unlisted option or wrapper
/// (`env -P`, `exec -a`, `caffeinate -t`, `time -o`). Unknown is not guessed:
/// the caller falls back to scanning every word up to a sink (review 3249 F1).
fn wrapper_option_kind(wrapper: &str, opt: &str) -> Option<bool> {
    let (value, alone): (&[&str], &[&str]) = match wrapper {
        "timeout" => (
            &["-s", "-k", "--signal", "--kill-after"],
            &["--preserve-status", "--foreground", "-v", "--verbose"],
        ),
        "nice" => (&["-n", "--adjustment"], &[]),
        "env" => (
            &["-u", "--unset", "-C", "--chdir"],
            &["-i", "--ignore-environment", "-0", "--null", "-v", "-"],
        ),
        "sudo" | "doas" => (
            &["-u", "-g", "-C", "-h", "-p", "-U", "-r", "-t"],
            &["-E", "-H", "-n", "-k"],
        ),
        "stdbuf" => (&["-i", "-o", "-e"], &[]),
        "command" => (&[], &["-p"]),
        _ => return None,
    };
    if value.contains(&opt) {
        return Some(true);
    }
    if alone.contains(&opt) {
        return Some(false);
    }
    // `--signal=KILL`, `-oL`: a value-taking option with its value attached.
    let attached = match opt.split_once('=') {
        Some((name, _)) => value.contains(&name),
        // `get`, not `[..2]`: a multibyte option must not panic (review 5985 F2).
        None => {
            opt.len() > 2
                && !opt.starts_with("--")
                && opt.get(..2).is_some_and(|p| value.contains(&p))
        }
    };
    if attached {
        return Some(false);
    }
    // `nice -10`
    if wrapper == "nice" && opt[1..].chars().all(|c| c.is_ascii_digit()) && opt.len() > 1 {
        return Some(false);
    }
    None
}

/// Textual fallback for a line the parser cannot read: some `|` is followed
/// (past `(`, `{` and blanks) by a pipe-sink word whose own words up to the
/// next `)`, `}`, `;`, `&` or `|` are all options — a shell reading its program
/// from the pipe (backlog 4c9b5b32 item 39). Over-matching only refuses a line
/// the parser already could not judge.
fn text_pipes_into_bare_sink(t: &Table, cmd: &str) -> bool {
    cmd.split('|').skip(1).any(|after| {
        let rest = after.trim_start_matches(|c: char| c == '(' || c == '{' || c.is_whitespace());
        // A `}` ends the segment only as a group close (after a blank), not
        // inside a brace expansion (`env -u {a,cat} sh`).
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
        let name_of = |w: &str| w.rsplit('/').next().unwrap_or(w).to_string();
        // After a wrapper, skip only ITS words -- options, their values, the
        // `timeout` duration, `env` NAME=V -- so the next word is the command it
        // runs (item 42: `timeout 5 bash`, `nice -n 5 bash`, `env -u X bash`);
        // a sink name further on is only an argument (item 49:
        // `timeout 5 grep sh`). `command -v|-V` only looks a name up.
        // An option this cannot read (wrapper_option_kind None) is not
        // guessed: every word up to a sink is skipped, as before item 49.
        let mut i = 0;
        let mut unknown = false;
        let mut via_time = false;
        'wrappers: while let Some(w) = words.get(i).map(|w| name_of(w)) {
            if !t.pipe_wrappers.iter().any(|s| *s == w) {
                break;
            }
            i += 1;
            // `time` is a keyword: it runs a FUNCTION of the next name, and a
            // function may be inherited (BASH_FUNC_x%%, export -f) unseen in
            // the text -- no NON_LAUNCHERS stop after it (review 0fa0).
            via_time |= w == "time";
            let mut duration = w == "timeout";
            while let Some(&x) = words.get(i) {
                if w == "command" && (x == "-v" || x == "-V") {
                    return false;
                }
                if x.starts_with('-') && x != "-" || (x == "-" && w == "env") {
                    match wrapper_option_kind(&w, x) {
                        Some(takes_value) => i += 1 + usize::from(takes_value),
                        None => {
                            unknown = true;
                            break 'wrappers;
                        }
                    }
                } else if x.contains('=') && ["env", "sudo", "doas"].contains(&w.as_str()) {
                    i += 1;
                } else if duration {
                    duration = false;
                    i += 1;
                } else {
                    break;
                }
            }
        }
        // The command a wrapper runs may itself be a launcher (`setsid bash`,
        // `xargs bash`, `script -q /dev/null bash`; review 5985 F1): only a
        // command known not to run its arguments ends the scan there. Not
        // `sort` (`--compress-program` runs a program on the piped data) nor
        // `rg` (`--pre`); only a bare name -- `./cat` may be anything (review
        // 1677).
        const NON_LAUNCHERS: &[&str] = &[
            "grep", "egrep", "fgrep", "echo", "printf", "cat", "head", "tail", "wc", "uniq", "ls",
            "tr", "cut", "which",
        ];
        // A name the line may redefine -- a function (`cat(){ …; }`,
        // `function cat`), PATH, `hash -p`, an alias, `enable` -- is not
        // trusted: the scan goes on (review 9a4d).
        let compact: String = cmd.chars().filter(|c| !c.is_whitespace()).collect();
        // The whitespace split is the shell's word split only for a plain
        // line: a quote, escape, expansion, glob or brace may move a word
        // boundary (`env -u 'a cat b' sh`, `env -u {a,cat} sh`), and a sourced
        // file may change PATH (review 8c3d) -- then the scan goes on too.
        let may_shadow = via_time || compact.contains("()")
            || cmd.contains(['\'', '"', '\\', '$', '`', '{', '}', '*', '?', '[', '~'])
            || cmd.split_whitespace().any(|w| w == "." || w == "source")
            || ["function", "path", "hash", "alias", "enable"]
                .iter()
                .any(|k| cmd.to_ascii_lowercase().contains(k))
            // ALLOWLIST, not a blocklist (review d089: `env -u > cat X sh`):
            // the stop needs a segment made only of alphanumerics, blanks and
            // `_ - . / : ,` -- any other character keeps the scan going.
            || !rest[..end]
                .chars()
                // only the ASCII space: Unicode spaces, tab, CR, LF are not
                // the shell's split / a segment end here (review 6023)
                .all(|c| c.is_ascii_alphanumeric() || " _-./:,".contains(c));
        if i > 0
            && words.get(i).is_some_and(|w| {
                let n = name_of(w);
                !t.pipe_sinks.iter().any(|s| *s == n)
                    && !(NON_LAUNCHERS.contains(w) && !w.contains('/') && !may_shadow)
            })
        {
            unknown = true;
        }
        if unknown {
            while words
                .get(i)
                .is_some_and(|w| !t.pipe_sinks.iter().any(|s| *s == name_of(w)))
            {
                i += 1;
            }
        }
        let Some(first) = words.get(i) else {
            return false;
        };
        let name = name_of(first);
        let after = words[i + 1..].iter().copied();
        t.pipe_sinks.iter().any(|s| *s == name)
            && (shell_reads_stdin_flag(&name, after.clone())
                || words[i + 1..].iter().all(|w| w.starts_with('-')))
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
