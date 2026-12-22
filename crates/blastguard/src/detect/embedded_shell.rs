//! The programs a line LITERALLY hands to a shell (docs/specs/blastguard-policy.md section 0).
//!
//! The principle: a program handed to a shell gets exactly the verdict it would get typed at the
//! prompt with the same cwd, variables and substitutions included. A heredoc or here-string body
//! read by `bash` / `sh` / `zsh` / `dash` / `ksh` (also behind `env`, `sudo -u x`, `timeout 5`,
//! ...), the operand of `sh -c`, an `eval`, `echo LIT | sh`, `bash <(echo LIT)`,
//! `bash < <(echo LIT)`, `source /dev/stdin <<EOF` and `source <(echo LIT)` is command text that
//! WILL run. This module only finds that text: when it holds expansions (`$HOME`, `$(pwd)`) the
//! text is returned as written, and the caller's ordinary rules judge it with the values
//! undetermined, as they do for the same text typed. A heredoc whose reader is not a shell
//! (`cat > n.md <<EOF`) yields nothing: it is data. A program that is only an expansion
//! (`bash -c "$X"`, `bash -c "$(cat f)"`) is returned as that expansion, and typed alone it is
//! refused as a command nobody can read. Text it cannot find (a line over the parser's byte cap, a
//! piped non-literal producer such as `cat f | bash`) yields nothing here; the complex-form rule
//! judges those.

use super::ast::{analyze, literal_output, program_source, Analysis, ProgramSource, StdinSource};
use super::ast::{Context, Quoting, RedirOp, RedirTarget, Script, SimpleCommand, Value, Word};
use super::function_calls::function_call_reading;
use super::lookup_shell::{shell_function_names, Lookup};
use super::shell_lex::ShellLexed;

const SHELLS: [&str; 5] = ["bash", "sh", "zsh", "dash", "ksh"];
const SOURCERS: [&str; 2] = ["source", "."];
const WRAPPERS: [&str; 19] = [
    "taskset",
    "chrt",
    "watch",
    "flock",
    "env",
    "sudo",
    "doas",
    "exec",
    "nohup",
    "command",
    "time",
    "timeout",
    "nice",
    "caffeinate",
    "setsid",
    "stdbuf",
    "ionice",
    "arch",
    "builtin",
];

fn base(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// Index of the first word of `cmd` that names a shell (or `source` / `.`), possibly behind
/// wrappers.
pub(super) fn shell_index(cmd: &SimpleCommand) -> Option<usize> {
    let Value::Literal(first) = &cmd.argv.first()?.value else {
        return None;
    };
    let is_target = |s: &str| SHELLS.contains(&base(s)) || SOURCERS.contains(&s);
    if is_target(first) {
        return Some(0);
    }
    if !WRAPPERS.contains(&base(first)) {
        return None;
    }
    cmd.argv
        .iter()
        .position(|w| matches!(&w.value, Value::Literal(s) if is_target(s)))
}

/// `argv` from the first word that names `name`, when the command is `name` itself or starts
/// with a [`WRAPPERS`] word (`nohup`, `env`, `timeout 5`, `nice -n 3`, ...). As in
/// [`shell_index`], the wrappers' own options are not aligned: the first literal `name` word is
/// taken, which can only judge one more word as a program.
fn behind_wrappers<'a>(argv: &'a [Word], name: &str) -> Option<&'a [Word]> {
    let Value::Literal(first) = &argv.first()?.value else {
        return None;
    };
    if base(first) != name && !WRAPPERS.contains(&base(first)) {
        return None;
    }
    let at = argv
        .iter()
        .position(|w| matches!(&w.value, Value::Literal(s) if base(s) == name))?;
    argv.get(at..)
}

/// The text a shell would read from the word `w` as written: a double-quoted or bare word keeps
/// its expansions (`cd $DIR && make`), with the quotes taken off and `\"` `\$` `\\` `` \` ``
/// unescaped; a single-quoted word is its value.
fn word_text(w: &Word) -> String {
    if let Value::Literal(s) = &w.value {
        return s.clone();
    }
    match w.quoting {
        Quoting::Double => {
            let r = w.raw.as_str();
            let inner = r
                .strip_prefix('"')
                .and_then(|r| r.strip_suffix('"'))
                .unwrap_or(r);
            unescape(inner)
        }
        _ => w.raw.clone(),
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(&n) = it.peek() {
                if matches!(n, '"' | '$' | '\\' | '`') {
                    out.push(n);
                    it.next();
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

/// The `-c` program word of a shell command (`-c`, `-lc`, `-ec`, ...), when there is one.
fn dash_c_operand(argv: &[Word]) -> Option<&Word> {
    let mut i = 1;
    while let Some(w) = argv.get(i) {
        let Value::Literal(t) = &w.value else {
            return None;
        };
        if t.starts_with('-') && !t.starts_with("--") && t.contains('c') {
            return argv.get(i + 1);
        }
        if !t.starts_with('-') && !t.starts_with('+') {
            return None;
        }
        // `-o pipefail` / `-euo pipefail` / `+O extglob`: a cluster ending in `o` or `O` takes the
        // next word as its argument, which is not the program.
        if t.len() > 1 && !t.starts_with("--") && (t.ends_with('o') || t.ends_with('O')) {
            i += 1;
        }
        i += 1;
    }
    None
}

/// The `-c STRING` / `--command STRING` word of `flock [options] FILE -c STRING`, which flock
/// runs through `sh -c`. Options before FILE (and `-c` right after FILE) are read; a word after
/// FILE that is not `-c` starts the plain command form, which has no string.
fn flock_dash_c_operand(argv: &[Word]) -> Option<&Word> {
    let head = argv.first()?;
    if !matches!(&head.value, Value::Literal(s) if base(s) == "flock") {
        return None;
    }
    let mut i = 1;
    let mut file_seen = false;
    while let Some(w) = argv.get(i) {
        let Value::Literal(t) = &w.value else {
            if file_seen {
                return None;
            }
            file_seen = true;
            i += 1;
            continue;
        };
        // getopt_long accepts any unambiguous prefix (`--comm`); a shorter one (`--co`) is an
        // error in flock, but reading it as `--command` only judges one more word.
        if t == "-c" || (t.len() >= 3 && "--command".starts_with(t.as_str())) {
            return argv.get(i + 1);
        }
        if t.starts_with('-') && t.len() > 1 && !t.starts_with("--") && t[1..].contains('c') {
            // `-nc STRING` style bundle, or `-cSTRING`: the string is the next word (a bundle)
            // or the rest of this word; either way the next word is also read (over-matching
            // only judges one more word as a program).
            return argv.get(i + 1);
        }
        if t.starts_with('-') && t.len() > 1 {
            i += if matches!(
                t.as_str(),
                "-w" | "--timeout" | "-E" | "--conflict-exit-code"
            ) {
                2
            } else {
                1
            };
            continue;
        }
        if file_seen {
            return None;
        }
        file_seen = true;
        i += 1;
    }
    None
}

/// The `-c STRING` / `--command STRING` word of util-linux `script [options] [FILE]` and
/// `runuser [options] [USER] -c STRING`, which hand STRING to the shell. Options are read until
/// the first non-option word; like [`flock_dash_c_operand`], a bundle holding `c` (`-qc`, `-cSTR`)
/// returns the next word, and over-matching only judges one more word as a program. BSD
/// `script [-q] FILE CMD…` has no `-c` string, so it returns `None` and its words stay plain
/// wrapped-command candidates.
fn script_dash_c_operand<'a>(argv: &'a [Word], name: &str) -> Option<&'a Word> {
    let head = argv.first()?;
    if !matches!(&head.value, Value::Literal(s) if base(s) == name) {
        return None;
    }
    let mut i = 1;
    while let Some(w) = argv.get(i) {
        let Value::Literal(t) = &w.value else {
            i += 1;
            continue;
        };
        if t == "--" {
            return None;
        }
        if t == "-c" || (t.len() >= 3 && "--command".starts_with(t.as_str())) {
            return argv.get(i + 1);
        }
        if t.starts_with('-') && t.len() > 1 && !t.starts_with("--") && t[1..].contains('c') {
            return argv.get(i + 1);
        }
        if !t.starts_with('-') {
            // First operand (FILE, USER or BSD `script`'s FILE): options are over.
            return None;
        }
        // Options that take a separate value word (`-E when`, `-T FILE`, `-u USER`, `-s SHELL`).
        i += if matches!(
            t.as_str(),
            "-E" | "-I" | "-O" | "-B" | "-m" | "-T" | "-u" | "-g" | "-G" | "-s" | "-w"
        ) {
            2
        } else {
            1
        };
    }
    None
}

/// The shell text `watch OPERANDS` runs when it is not in `-x` / `--exec` form: the operands
/// joined by spaces and handed to `sh -c`.
fn watch_shell_operands(argv: &[Word]) -> Option<String> {
    let head = argv.first()?;
    if !matches!(&head.value, Value::Literal(s) if base(s) == "watch") {
        return None;
    }
    let mut i = 1;
    while let Some(w) = argv.get(i) {
        let Value::Literal(t) = &w.value else {
            break;
        };
        if t == "--" {
            i += 1;
            break;
        }
        if !(t.starts_with('-') && t.len() > 1) {
            break;
        }
        if t == "--exec" || (!t.starts_with("--") && t[1..].contains('x')) {
            return None; // exec form: the operands are an argv, not a shell string
        }
        i += if matches!(t.as_str(), "-n" | "--interval") {
            2
        } else {
            1
        };
    }
    let words: Vec<String> = argv.get(i..)?.iter().map(word_text).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// What the process substitution `<(INNER)` hands over when INNER is a plain `echo` / `printf`.
fn writer_text(inner: &str) -> Option<String> {
    let Analysis::Known(s) = analyze(inner) else {
        return None;
    };
    // Commands inside a substitution of the echo's own words (`echo "$(date)"`) are text of the
    // program, not a second writer: the one command left is the echo.
    let outer: Vec<&SimpleCommand> = s
        .commands
        .iter()
        .filter(|c| {
            !matches!(
                c.context,
                Context::CommandSubstitution | Context::ProcessSubstitution
            )
        })
        .collect();
    let [only] = outer.as_slice() else {
        return None;
    };
    if let Some(text) = literal_output(only) {
        return Some(text);
    }
    let Some(Value::Literal(name)) = only.argv.first().map(|w| &w.value) else {
        return None;
    };
    if base(name) != "echo" || !only.redirects.is_empty() {
        return None;
    }
    let words: Vec<String> = only.argv[1..].iter().map(word_text).collect();
    let text = words.join(" ");
    // The tool's shell is zsh, whose `echo` turns `\n` into a newline: the reader gets the escaped
    // reading (`bash <(echo 'echo hi\nrm -rf /etc')` runs a second command). The unescaped
    // reading of the same words is plain text with no `\n`, so the escaped one is the one judged.
    let text = if text.contains('\\') {
        echo_escapes(&text)
    } else {
        text
    };
    let text = resolve_literal_echo_substs(&text);
    Some(format!("{text}\n"))
}

/// `$(echo WORD)` with a plain WORD (letters, digits and `._/-=:+,@% `) is that WORD: the program
/// text then reads as typed (`bash <(echo "$(echo hi)")` runs `hi`). Any other substitution stays
/// as written, so the plain-text judgement sees an expansion it cannot determine.
fn resolve_literal_echo_substs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("$(echo ") {
        out.push_str(&rest[..at]);
        let body = &rest[at + 7..];
        let plain = |c: char| c.is_ascii_alphanumeric() || "._/-=:+,@% ".contains(c);
        match body.find(')') {
            Some(end) if body[..end].chars().all(plain) => {
                out.push_str(body[..end].trim());
                rest = &body[end + 1..];
            }
            _ => {
                out.push_str("$(echo ");
                rest = body;
            }
        }
    }
    out.push_str(rest);
    out
}

/// What zsh's `echo` writes for `s`: `\n \t \r \a \b \f \v \e \\` are replaced; any other
/// backslash sequence is kept as written.
fn echo_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('a') => out.push('\u{7}'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('v') => out.push('\u{b}'),
            Some('e') => out.push('\u{1b}'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn proc_subst_inner(raw: &str) -> Option<&str> {
    raw.strip_prefix("<(")?.strip_suffix(')')
}

/// The text the command's stdin carries, read from its own redirection (a heredoc or here-string,
/// with expansions kept; `< <(echo LIT)`).
fn stdin_text(command: &str, c: &SimpleCommand) -> Option<String> {
    for r in &c.redirects {
        match &r.target {
            RedirTarget::HereDoc(h) => {
                let body = command.get(h.body_span.clone())?;
                let body = if h.strip_tabs {
                    body.lines()
                        .map(|l| l.trim_start_matches('\t'))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    body.to_string()
                };
                return Some(match &h.body {
                    Value::Literal(s) => s.clone(),
                    Value::Undetermined(_) if h.quoted => body,
                    Value::Undetermined(_) => unescape(&body),
                });
            }
            RedirTarget::HereString(v) => {
                if let Value::Literal(s) = v {
                    return Some(s.clone());
                }
                let text = command.get(r.span.clone())?;
                let word = text.trim_start_matches(['<', '0', ' ']);
                let word = word.trim();
                let inner = word
                    .strip_prefix('"')
                    .and_then(|w| w.strip_suffix('"'))
                    .map_or_else(|| word.to_string(), unescape);
                return Some(inner);
            }
            RedirTarget::ProcessSubstitution if r.op == RedirOp::In => {
                let text = command.get(r.span.clone())?;
                let at = text.find("<(")?;
                return writer_text(proc_subst_inner(text[at..].trim())?);
            }
            _ => {}
        }
    }
    None
}

/// The programs the line hands to a shell, in order, without duplicates.
pub fn shell_programs(command: &str) -> Vec<String> {
    let fns = shell_function_names(command);
    let mut out = programs_of(command, &fns);
    // A function body runs when the function is CALLED (backlog 4edcc9cf): the line spelt the way
    // it runs (calls replaced by their bodies, with the call's here-document) hands a shell the
    // same programs the body would hand it typed in place.
    if let ShellLexed::Text(inlined) = function_call_reading(command) {
        for p in programs_of(&inlined, &fns) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The text a command's stdin carries when the command is not itself redirected but sits inside a
/// redirected group (`{ bash; } <<'EOF'`): the group's here-document / here-string. The
/// smallest enclosing redirected group wins.
fn group_stdin_text(command: &str, script: &Script, c: &SimpleCommand) -> Option<String> {
    script
        .commands
        .iter()
        .filter(|k| {
            k.argv.is_empty()
                && k.span.start <= c.span.start
                && c.span.end <= k.span.end
                && k.span != c.span
        })
        .min_by_key(|k| k.span.end - k.span.start)
        .and_then(|k| stdin_text(command, k))
}

/// The program a command that a lookup change may have turned into a shell is fed on stdin.
fn reread_program(
    command: &str,
    script: &Script,
    lookup: &Lookup,
    c: &SimpleCommand,
) -> Option<String> {
    let first = lit_text(c.argv.first()?)?;
    let name = if WRAPPERS.contains(&base(first)) {
        c.argv
            .iter()
            .skip(1)
            .filter_map(lit_text)
            .find(|s| !s.starts_with('-'))?
    } else {
        first
    };
    if !lookup.may_be_reread(name) {
        return None;
    }
    if let StdinSource::Literal(b) = &c.stdin {
        return Some(b.clone());
    }
    stdin_text(command, c).or_else(|| group_stdin_text(command, script, c))
}

fn lit_text(w: &Word) -> Option<&str> {
    match &w.value {
        Value::Literal(s) => Some(s.as_str()),
        _ => None,
    }
}

/// For a line the parser cannot read (`printf -v PAGER "$P"`, `declare -n r=PAGER`):
/// the textual words of each `;` / `&` / `|` / newline piece, checked for a
/// command-running variable given a run-time value (item 61). Over-matching
/// only refuses a line that could not be judged anyway.
fn textual_exec_var_programs(command: &str) -> Vec<String> {
    let exec = |n: &str| super::executors::EXEC_ENV_VARS.contains(&n);
    let runtime = |raw: &str| raw.contains('$') || raw.contains('`');
    let unq = |s: &str| s.trim_matches(['\'', '"']).to_string();
    let pieces: Vec<Vec<&str>> = command
        .split([';', '&', '|', '\n'])
        .map(|p| p.split_whitespace().collect())
        .collect();
    let mut refs: Vec<(String, String)> = Vec::new();
    for w in &pieces {
        if w.first()
            .is_some_and(|h| ["declare", "typeset", "local"].contains(h))
            && w.iter().any(|x| x.starts_with('-') && x.contains('n'))
        {
            for x in &w[1..] {
                if let Some((r, t)) = x.split_once('=') {
                    refs.push((r.to_string(), unq(t)));
                }
            }
        }
    }
    let target = |n: &str| -> String {
        let n = unq(n);
        let n = n.trim_end_matches('+');
        let n = n.split('[').next().unwrap_or(n).to_string();
        refs.iter()
            .find(|(r, _)| *r == n)
            .map_or(n, |(_, t)| t.clone())
    };
    let mut out = Vec::new();
    for w in &pieces {
        for (k, x) in w.iter().enumerate() {
            // NAME=VALUE anywhere (bare, export, env, declare …)
            if let Some((n, v)) = unq(x).split_once('=') {
                if exec(&target(n)) && runtime(v) {
                    out.push(unq(v));
                }
            }
            // printf -v NAME … / printf -vNAME …: any later expanding word
            if w.first() == Some(&"printf") {
                let name = if *x == "-v" {
                    w.get(k + 1).map(|n| (n.to_string(), k + 2))
                } else {
                    x.strip_prefix("-v")
                        .filter(|n| !n.is_empty())
                        .map(|n| (n.to_string(), k + 1))
                };
                if let Some((n, from)) = name {
                    if exec(&target(&n)) {
                        for a in w.iter().skip(from).filter(|a| runtime(a)) {
                            out.push(unq(a));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Item 66: spellings that set a command-running variable from a run-time
/// value without a `NAME=VALUE` word -- `for NAME in …`, `read` / `mapfile` /
/// `readarray NAME` (here-string or the last pipeline element under zsh), and
/// an indirect name (`export "$n=$P"`, `declare -x "$n=$P"`,
/// `printf -v "$n" … "$P"`) whose target may be any variable. Each yields a
/// program whose command word is undetermined, which complex_form refuses.
fn textual_exec_var_extra(command: &str) -> Vec<String> {
    const UNDETERMINED: &str = "$__blastguard_runtime_value";
    // A name with its quotes removed anywhere (`PA"GER"` is PAGER: item 70).
    let exec = |n: &str| {
        let n: String = n.chars().filter(|c| !matches!(c, '\'' | '"')).collect();
        super::executors::EXEC_ENV_VARS.contains(&n.split('[').next().unwrap_or(&n))
    };
    let runtime = |s: &str| s.contains('$') || s.contains('`');
    // Words that precede the command word without being it (item 69):
    // compound keywords, `{` / `(` / `!` / `time`, the builtin-runners, and
    // `NAME=VALUE` prefix assignments.
    let prefix = |x: &str| {
        matches!(
            x,
            "do" | "then"
                | "else"
                | "elif"
                | "if"
                | "while"
                | "until"
                | "{"
                | "("
                | "!"
                | "time"
                | "builtin"
                | "command"
                | "noglob"
                | "nocorrect"
        ) || x.split_once('=').is_some_and(|(n, _)| {
            !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    let mut hit = false;
    // Both readings are scanned and their hits united (review bcf0 F1): the
    // redirection-aware split can only ADD hits to the 0.2.1846 split, never
    // hide one, even where it mistakes an escaped `\>` for an operator.
    let mut all_pieces = quote_aware_pieces(command, false);
    all_pieces.extend(quote_aware_pieces(command, true));
    for owned in all_pieces {
        let all: Vec<&str> = owned.iter().map(String::as_str).collect();
        // Prefix words, and redirections (`>f`, `&>/dev/null`, `> f`) that may
        // stand before the command word (review bcf0 F2).
        let mut start = 0;
        while let Some(x) = all.get(start) {
            let op = x.trim_start_matches(|c: char| c.is_ascii_digit());
            if prefix(x) {
                start += 1;
            } else if op.starts_with(['<', '>']) || op.starts_with("&>") {
                let bare = op.trim_start_matches(['<', '>', '&', '|']).is_empty();
                start += if bare { 2 } else { 1 };
            } else {
                break;
            }
        }
        let w = all.get(start..).unwrap_or(&[]);
        let Some(head) = w.first().copied() else {
            continue;
        };
        match head {
            "for" | "select" => {
                if w.get(1).is_some_and(|n| exec(n)) && w.iter().skip(2).any(|x| runtime(x)) {
                    hit = true;
                }
            }
            "read" | "mapfile" | "readarray" => {
                // Options that take an argument: that argument is not a name.
                let mut skip_next = false;
                for x in w.iter().skip(1) {
                    // An option argument is skipped unless it names a command
                    // variable itself (an option table that is wrong for some
                    // shell must not hide `PAGER`).
                    if skip_next && !exec(x) {
                        skip_next = false;
                        continue;
                    }
                    skip_next = false;
                    if x.starts_with('-') {
                        // `-p` or bundled `-rp`: the LAST letter decides whether
                        // the next word is its argument (`-rt5` carries it).
                        let takes_arg = if head == "read" { "dinNptu" } else { "dnOsuCc" };
                        let letters = &x[1..];
                        skip_next = !letters.is_empty()
                            && letters.chars().all(|c| c.is_ascii_alphabetic())
                            && letters
                                .chars()
                                .last()
                                .is_some_and(|c| takes_arg.contains(c));
                        continue;
                    }
                    // A redirection (`<`, `< f`, `<f`, `2>/dev/null`, `<<< x`) is
                    // not a name, but names may follow it (review b197 F1): skip
                    // the redirection and, for a bare operator, its operand.
                    let op = x.trim_start_matches(|c: char| c.is_ascii_digit());
                    if op.starts_with('<') || op.starts_with('>') {
                        skip_next = op.trim_start_matches(['<', '>', '&', '|']).is_empty();
                        continue;
                    }
                    // a named exec var, or an indirect name (`"$n"`) that may be one
                    if exec(x) || runtime(x) {
                        hit = true;
                    }
                }
            }
            "export" | "declare" | "typeset" | "local" | "readonly" | "printf" => {
                for (k, x) in w.iter().enumerate().skip(1) {
                    let x = x.trim_matches(['\'', '"']);
                    // `"$n=$P"`: the assigned name is itself undetermined
                    // (a printf argument is text, not an assignment: item 68)
                    if let Some((n, v)) = x.split_once('=') {
                        if head != "printf" && runtime(n) && runtime(v) {
                            hit = true;
                        }
                    }
                    // `printf -v "$n" … "$P"`
                    if head == "printf"
                        && *w.get(k.wrapping_sub(1)).unwrap_or(&"") == "-v"
                        && runtime(x)
                        && w.iter().skip(k + 1).any(|a| runtime(a))
                    {
                        hit = true;
                    }
                }
            }
            _ => {}
        }
    }
    if hit {
        vec![UNDETERMINED.to_string()]
    } else {
        Vec::new()
    }
}

/// The `;` / `&` / `|` / newline pieces of `command`, each split into words,
/// where a separator or blank inside '…' / "…" (or after a backslash outside
/// single quotes) does not split: quoted text is an argument, not a command
/// (item 67). The quote characters stay in the words. A line whose quotes do
/// not close falls back to the plain split, which over-reads rather than
/// under-reads.
/// Whether the `&` / `|` at `c` belongs to a redirection operator rather than
/// separating commands: `<&` `>&` `>|` (after `<`/`>`) and `&>` / `&>>`
/// (item 71: `read <&3 PAGER` was cut before the name).
fn redirection_amp(prev: Option<char>, c: char, next: Option<char>) -> bool {
    matches!(prev, Some('<' | '>')) || (c == '&' && next == Some('>'))
}

/// The `;` / `&` / `|` / newline pieces of `command`, ignoring quoting, each
/// split at blanks -- except that a redirection's `&` / `|` does not split.
fn plain_pieces(command: &str, keep_redir: bool) -> Vec<Vec<String>> {
    let chars: Vec<char> = command.chars().collect();
    let mut pieces: Vec<String> = vec![String::new()];
    for (i, &c) in chars.iter().enumerate() {
        let sep = match c {
            ';' | '\n' => true,
            '&' | '|' => {
                !keep_redir
                    || !redirection_amp(
                        i.checked_sub(1).map(|j| chars[j]),
                        c,
                        chars.get(i + 1).copied(),
                    )
            }
            _ => false,
        };
        if sep {
            pieces.push(String::new());
        } else if let Some(last) = pieces.last_mut() {
            last.push(c);
        }
    }
    pieces
        .iter()
        .map(|p| p.split_whitespace().map(str::to_string).collect())
        .collect()
}

fn quote_aware_pieces(command: &str, keep_redir: bool) -> Vec<Vec<String>> {
    let plain = || plain_pieces(command, keep_redir);
    // Constructs whose quoting this scanner does not model -- a `#` comment
    // (its quote opens nothing), a here-document body, `$'…'`, a quote nested
    // in `$(…)` / backticks, a backslash -- take the plain split: a quote the
    // scanner pairs differently from the shell must not hide a command
    // (review c540 F1).
    // Allow-list, not a deny-list of markers (review 8172 F1: `"${x:-"'"}"`
    // nests a quote context no marker named): the quote-aware reading is used
    // only on a line of printable ASCII, blanks and newlines with no character
    // that can open a nested quote context or a comment / here-doc / escape.
    // In what is left, '…' and "…" can only contain literal text and `$NAME`,
    // which this scanner pairs exactly as the shell does.
    let nesting = |c: char| "#<\\`{}[]()".contains(c);
    let simple = command
        .chars()
        .all(|c| (c == '\n' || c == ' ' || c == '\t' || c.is_ascii_graphic()) && !nesting(c))
        && !command.contains("$'")
        && !command.contains("$\"");
    if !simple {
        return plain();
    }
    let mut pieces: Vec<Vec<String>> = vec![Vec::new()];
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars();
    let flush = |word: &mut String, pieces: &mut Vec<Vec<String>>| {
        if !word.is_empty() {
            if let Some(last) = pieces.last_mut() {
                last.push(std::mem::take(word));
            }
        }
    };
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => {
                quote = None;
                word.push(c);
            }
            (Some('"'), '\\') | (None, '\\') => {
                word.push(c);
                if let Some(n) = chars.next() {
                    word.push(n);
                }
            }
            (Some(_), _) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                word.push(c);
            }
            (None, '&' | '|')
                if keep_redir && redirection_amp(word.chars().last(), c, chars.clone().next()) =>
            {
                word.push(c);
            }
            (None, ';' | '&' | '|' | '\n') => {
                flush(&mut word, &mut pieces);
                pieces.push(Vec::new());
            }
            (None, c) if c.is_whitespace() => flush(&mut word, &mut pieces),
            (None, _) => word.push(c),
        }
    }
    if quote.is_some() {
        return plain();
    }
    flush(&mut word, &mut pieces);
    pieces
}

fn programs_of(command: &str, fns: &[String]) -> Vec<String> {
    let mut v = programs_of_inner(command, fns);
    for p in textual_exec_var_extra(command) {
        if !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

fn programs_of_inner(command: &str, fns: &[String]) -> Vec<String> {
    let Analysis::Known(script) = analyze(command) else {
        return textual_exec_var_programs(command);
    };
    let lookup = Lookup::read(&script.commands).with_names(fns);
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !s.trim().is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    // `declare -n r=PAGER` (also typeset / local): `r` names PAGER (item 61).
    let mut namerefs: Vec<(String, String)> = Vec::new();
    for c in &script.commands {
        let words: Vec<&str> = c.argv.iter().map(|w| w.raw.as_str()).collect();
        if words
            .first()
            .is_some_and(|h| ["declare", "typeset", "local"].contains(h))
            && words.iter().any(|w| w.starts_with('-') && w.contains('n'))
        {
            for w in &words[1..] {
                if let Some((r, t)) = w.split_once('=') {
                    namerefs.push((r.to_string(), t.trim_matches(['\'', '"']).to_string()));
                }
            }
        }
    }
    for c in &script.commands {
        // `GIT_SSH_COMMAND="$X" git fetch`: a command-running variable whose value
        // expands at run time hands that value to a shell, like `sh -c "$X"`
        // (policy §0 (b), l.122; backlog 4c9b5b32 item 56). Literal values are
        // judged by `executors::env_exec_var_verdict`.
        // The same for `env NAME=V cmd` and `export NAME=V` / declare / typeset /
        // readonly / local (item 57): the exported value reaches later programs.
        let runtime_program = |name: &str, raw: &str| -> Option<String> {
            let raw = raw.trim();
            // `PAGER+=`, `PAGER[0]=`, `"PAGER"`, and a nameref `r` of
            // `declare -n r=PAGER` all name PAGER (item 61).
            let name = name.trim_matches(['\'', '"']).trim_end_matches('+');
            let name = name.split('[').next().unwrap_or(name);
            let name = namerefs
                .iter()
                .find(|(r, _)| r == name)
                .map_or(name, |(_, t)| t.as_str());
            (super::executors::EXEC_ENV_VARS.contains(&name)
                && (raw.contains('$') || raw.contains('`')))
            .then(|| {
                raw.strip_prefix('"')
                    .and_then(|r| r.strip_suffix('"'))
                    .or_else(|| raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
                    .unwrap_or(raw)
                    .to_string()
            })
        };
        // A bare `NAME="$X"` (no command word) counts too: a later
        // `export NAME` hands it on (item 60).
        for (name, w) in &c.assignments {
            if let Some(p) = runtime_program(name.trim_end_matches('+'), &w.raw) {
                push(p);
            }
        }
        let lit_base = |w: &Word| match &w.value {
            Value::Literal(s) => Some(base(s.as_str()).to_string()),
            _ => None,
        };
        // `command export …` / `builtin export …` (item 60).
        let head_at = c
            .argv
            .iter()
            .position(|w| !matches!(lit_base(w).as_deref(), Some("command" | "builtin")))
            .unwrap_or(c.argv.len());
        let head = c.argv.get(head_at).and_then(lit_base);
        if head.as_deref().is_some_and(|b| {
            ["env", "export", "declare", "typeset", "readonly", "local"].contains(&b)
        }) {
            for w in &c.argv[head_at + 1..] {
                // `"PAGER=$P"`: a quoted assignment word still assigns (item 60).
                let raw = w.raw.trim();
                let unq = raw
                    .strip_prefix('"')
                    .and_then(|r| r.strip_suffix('"'))
                    .unwrap_or(raw);
                if let Some((name, val)) = unq.split_once('=') {
                    if let Some(p) = runtime_program(name.trim_end_matches('+'), val) {
                        push(p);
                    }
                }
            }
        }
        // `printf -v NAME FMT ARGS`: an expanding argument becomes NAME's value.
        if head.as_deref() == Some("printf") {
            let words: Vec<&str> = c.argv.iter().map(|w| w.raw.as_str()).collect();
            // `-v NAME` or `-vNAME`; the FORMAT expands too (item 61).
            let target = words.iter().enumerate().find_map(|(k, w)| {
                if *w == "-v" {
                    words.get(k + 1).map(|n| (*n, k + 2))
                } else {
                    w.strip_prefix("-v")
                        .filter(|n| !n.is_empty())
                        .map(|n| (n, k + 1))
                }
            });
            if let Some((name, from)) = target {
                for raw in words.iter().skip(from) {
                    if let Some(p) = runtime_program(name, raw) {
                        push(p);
                    }
                }
            }
        }
        // `read [opts] NAME… <<< VALUE` (item 61).
        if head.as_deref() == Some("read") {
            for r in &c.redirects {
                if let RedirTarget::HereString(v) = &r.target {
                    if matches!(v, Value::Literal(_)) {
                        continue;
                    }
                    let text = command.get(r.span.clone()).unwrap_or("");
                    let raw = text.trim_start_matches(['<', '0', ' ']);
                    for w in c.argv.iter().skip(head_at + 1) {
                        if !w.raw.starts_with('-') {
                            if let Some(p) = runtime_program(&w.raw, raw) {
                                push(p);
                            }
                        }
                    }
                }
            }
        }
        // `eval ARGS`: the words are joined and read again as a command line.
        if let Some(Value::Literal(w)) = c.argv.first().map(|w| &w.value) {
            if base(w) == "eval" {
                let words: Vec<String> = c.argv[1..].iter().map(word_text).collect();
                push(words.join(" "));
                continue;
            }
        }
        // `flock FILE -c STRING` / `--command STRING` hands STRING to `sh -c`; `watch OPERANDS`
        // without `-x` joins its operands and hands them to `sh -c`.
        // Also behind other wrappers (`nohup flock F -c STRING`, `timeout 5 watch CMD`).
        if let Some(w) = behind_wrappers(&c.argv, "flock").and_then(flock_dash_c_operand) {
            push(word_text(w));
        }
        for name in ["script", "runuser"] {
            if let Some(w) =
                behind_wrappers(&c.argv, name).and_then(|argv| script_dash_c_operand(argv, name))
            {
                push(word_text(w));
            }
        }
        if let Some(text) = behind_wrappers(&c.argv, "watch").and_then(watch_shell_operands) {
            push(text);
        }
        let Some(i) = shell_index(c) else {
            if !lookup.is_empty() {
                if let Some(text) = reread_program(command, &script, &lookup, c) {
                    push(text);
                }
            }
            continue;
        };
        let mut t = c.clone();
        t.argv = c.argv[i..].to_vec();
        let is_source =
            matches!(&t.argv[0].value, Value::Literal(s) if SOURCERS.contains(&s.as_str()));
        let operand = t.argv[1..].iter().find(|w| !w.raw.starts_with('-'));
        // `bash <(echo LIT)` / `source <(echo LIT)`: a process substitution of a writer.
        if let Some(inner) = operand.and_then(|w| proc_subst_inner(&w.raw)) {
            if let Some(text) = writer_text(inner) {
                push(text);
            }
            continue;
        }
        if is_source {
            // `source /dev/stdin <<'EOF'`: what stdin carries is the program.
            let from_stdin = operand.is_some_and(|w| w.raw == "/dev/stdin" || w.raw == "-");
            if from_stdin {
                if let StdinSource::Literal(b) = &c.stdin {
                    push(b.clone());
                } else if let Some(text) = stdin_text(command, c) {
                    push(text);
                }
            }
            continue;
        }
        match program_source(&t) {
            Some(ProgramSource::InlineLiteral(b))
            | Some(ProgramSource::Stdin(StdinSource::Literal(b))) => push(b),
            Some(ProgramSource::Stdin(_)) => {
                if let Some(text) =
                    stdin_text(command, c).or_else(|| group_stdin_text(command, &script, c))
                {
                    push(text);
                }
            }
            _ => {
                if let Some(w) = dash_c_operand(&t.argv) {
                    push(word_text(w));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::shell_programs;

    #[test]
    fn finds_the_programs_a_shell_is_fed() {
        assert_eq!(
            shell_programs("bash <<'EOF'\nrm -rf x\nEOF"),
            ["rm -rf x\n"]
        );
        assert_eq!(shell_programs("env bash <<< 'ls'"), ["ls\n"]);
        assert_eq!(shell_programs("sh -c 'ls'"), ["ls"]);
        assert_eq!(shell_programs("bash <(echo 'ls -l')"), ["ls -l\n"]);
        assert_eq!(shell_programs("echo 'ls' | zsh"), ["ls\n"]);
        assert_eq!(shell_programs("eval 'ls' 'x'"), ["ls x"]);
        assert_eq!(shell_programs("timeout 5 bash -c 'ls'"), ["ls"]);
    }

    #[test]
    fn expansions_are_kept_as_written() {
        assert_eq!(
            shell_programs("bash <<EOF\necho $HOME\nsudo ls\nEOF"),
            ["echo $HOME\nsudo ls\n"]
        );
        assert_eq!(
            shell_programs("sh -c \"cd $DIR && make\""),
            ["cd $DIR && make"]
        );
        assert_eq!(shell_programs("bash -lc \"echo \\$USER\""), ["echo $USER"]);
        assert_eq!(shell_programs("bash -c \"$X\""), ["$X"]);
        assert_eq!(shell_programs("bash <<< \"rm -rf $X\""), ["rm -rf $X"]);
    }

    #[test]
    fn source_and_process_substitution_forms() {
        assert_eq!(
            shell_programs("source /dev/stdin <<'EOF'\nls\nEOF"),
            ["ls\n"]
        );
        assert_eq!(shell_programs("source <(echo 'ls')"), ["ls\n"]);
        assert_eq!(shell_programs("bash < <(echo 'ls')"), ["ls\n"]);
    }

    #[test]
    fn data_heredocs_and_plain_runs_yield_nothing() {
        assert!(shell_programs("cat > n.md <<'EOF'\nrm -rf x\nEOF").is_empty());
        assert!(shell_programs("echo bash <<'EOF'\nrm -rf x\nEOF").is_empty());
        assert!(shell_programs("bash script.sh").is_empty());
        assert!(shell_programs("bash script.sh <<EOF\nrm -rf x\nEOF").is_empty());
        assert!(shell_programs("ls").is_empty());
    }
}
