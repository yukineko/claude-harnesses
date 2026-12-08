//! Safe-shape allowlist for Bash commands (backlog 225d0cdf; user ruling 2026-12-08,
//! verbatim): "利便性は確保したいが、複雑なもので破壊することをよしとしない、なので
//! 複雑なものはdeny。その上で安全が保証されているものはできるだけallow" /
//! "安全を保証するためにblastguardを複雑にしすぎない" /
//! "テクニカルな手法はすべてDenyする" / "commandのadvisoryはあってもいい" /
//! AskUserQuestion answer "コマンド語 allowlist".
//!
//! This module only REJECTS. It never interprets a complex form, so there is no
//! analysis to get wrong: anything outside the shapes below is a Deny whose reason
//! tells the author to rewrite it as a simple command (or a script file).
//!
//! Syntax allowlist (everything else is refused): literal-word simple commands, quoted
//! literals, `cd <literal> &&` prefixes, `&&` chains, pipes, literal redirects,
//! heredocs whose delimiter is quoted, and globs.
//!
//! Refused syntax: `$` expansion of any kind (also inside double quotes), backticks,
//! `{..}`, `( )`, `;`, `||`, `&`, newline-separated lists, `#` comments, unquoted heredoc
//! delimiters, a command word that contains a quote or backslash, and an unterminated
//! quote or heredoc (cannot determine -> restrictive).
//!
//! Command-word allowlist (no denylist of dangerous words; those are always bypassable):
//! each simple command's first non-assignment word must be
//! - a word of the static [`ALLOW`] table (`git`, `cargo`, `ls`, `condukt`, ...), judged by
//!   its basename; a few of them have options that run a command and are refused
//!   (`git -c`, `sed` scripts other than `Np` / plain `s///`, `awk` `system`/`|`/`getline`,
//!   `tar --to-command` etc, `find -exec*`, `rg --pre`, `sort --compress-program`,
//!   `cargo --config`, `gh alias`, `npm exec`);
//! - an interpreter (bash/sh/zsh/dash/ksh/fish/python*/perl/ruby/node) whose FIRST
//!   argument is the script file: any word starting with `-` is refused at once (so no
//!   `-c`, `-e`, `-o posix -c`, stdin `-`), except python `-I` and `-m <module>`;
//!   no argument at all (code on stdin: heredoc, pipe) is refused;
//! - a relative path (`./x.sh`, `scripts/x.sh`): a script or project binary run directly.
//!
//! Every other word is refused with an advisory: `eval`, `source`, `.`, `alias`, `exec`,
//! `env`, `xargs`, `sudo`, `time`, `command`, loops and other keywords, unknown tools.

/// Prefix of every Deny reason built here (the mission filter keeps it).
pub const REASON_PREFIX: &str = "blastguard: complex shell syntax is denied";

fn refuse(what: &str, rewrite: &str) -> String {
    format!("{REASON_PREFIX} ({what}). Rewrite it as a simple command or an && chain: {rewrite}")
}

/// `Some(reason)` when `cmd` is outside the safe shapes; `None` when it is a safe shape.
pub fn violation(cmd: &str) -> Option<String> {
    scan(cmd).err()
}

#[derive(Default)]
struct Word {
    text: String,
    /// Any quote or backslash escape appeared in the word.
    quoted: bool,
    /// ...before the first `=` (so it is not a plain `NAME=value` assignment).
    name_quoted: bool,
}

/// Command words that are safe to run (a static table; extend it deliberately).
/// Anything else is refused: an unknown word cannot be vouched for, and a
/// denylist of "dangerous" words is always bypassable.
const ALLOW: &[&str] = &[
    // shell builtins / trivial
    "cd",
    "echo",
    "printf",
    "true",
    "false",
    "test",
    "[",
    "exit",
    "export",
    "unset",
    "sleep",
    ":",
    // files and text
    "ls",
    "cat",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "wc",
    "sort",
    "uniq",
    "cut",
    "tr",
    "mkdir",
    "rmdir",
    "cp",
    "mv",
    "rm",
    "touch",
    "ln",
    "chmod",
    "chown",
    "truncate",
    "dd",
    "install",
    "tee",
    "stat",
    "du",
    "df",
    "diff",
    "cmp",
    "comm",
    "paste",
    "join",
    "column",
    "fold",
    "nl",
    "tac",
    "rev",
    "seq",
    "shuf",
    "tree",
    "file",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "pwd",
    "date",
    "which",
    "id",
    "whoami",
    "uname",
    "hostname",
    "printenv",
    "ps",
    "kill",
    "base64",
    "sha256sum",
    "sha1sum",
    "md5sum",
    "xxd",
    "od",
    "hexdump",
    "jq",
    "yq",
    "awk",
    "sed",
    "find",
    // archives and network reads
    "tar",
    "gzip",
    "gunzip",
    "zcat",
    "bzip2",
    "xz",
    "zip",
    "unzip",
    "curl",
    "wget",
    // development tools
    "git",
    "gh",
    "cargo",
    "rustc",
    "rustfmt",
    "make",
    "npm",
    "pnpm",
    "go",
    "pytest",
    // this harness family
    "condukt",
    "backlog",
    "tdd",
    "fugu-router",
    "compass",
    "hypothesis",
    "overwatch",
    "blastguard",
    "reviewgate",
    "propguard",
    "specguard",
    "stuckguard",
    "mutategate",
    "parallelguard",
    "budgetguard",
    "autoflow",
    "ctxrot",
    "knowledge",
];

/// Interpreters: run only a script file (first argument), never code from `-c` / `-e`
/// / stdin. `python*` is matched separately.
const RUNNERS: &[&str] = &[
    "bash", "sh", "zsh", "dash", "ksh", "fish", "perl", "ruby", "node",
];

fn is_assignment(w: &Word) -> bool {
    !w.name_quoted
        && w.text.split_once('=').is_some_and(|(n, _)| {
            !n.is_empty() && n.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
}

fn is_python(name: &str) -> bool {
    name.strip_prefix("python")
        .is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// A safe `sed` script: `Np` / `N,Mp` / `s<d>pat<d>repl<d>flags` with flags that cannot
/// execute (`e`) or write (`w`). Anything else is refused.
fn sed_script_ok(sc: &str) -> bool {
    if let Some(body) = sc.strip_suffix('p') {
        return body
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '$');
    }
    let mut ch = sc.chars();
    if ch.next() != Some('s') {
        return false;
    }
    let Some(d) = ch
        .next()
        .filter(|d| !d.is_alphanumeric() && *d != '\\' && *d != ';')
    else {
        return false;
    };
    let parts: Vec<&str> = ch.as_str().split(d).collect();
    parts.len() == 3 && parts[2].chars().all(|c| "gpiImM0123456789".contains(c))
}

/// Options of an allowlisted tool that run another command (or write outside
/// the redirect model). `Some(what)` = refuse.
fn t(a: &Word) -> &str {
    a.text.as_str()
}

fn exec_option(name: &str, args: &[Word]) -> Option<&'static str> {
    match name {
        "git" => {
            // Global options come before the subcommand (`-C <dir>` takes a value).
            let mut i = 0;
            while i < args.len() && t(&args[i]).starts_with('-') {
                let a = t(&args[i]);
                if a == "-c" || (a.starts_with("-c") && !a.starts_with("--")) {
                    return Some("`git -c` can set a command-running config");
                }
                if a.starts_with("--config-env") || a.starts_with("--exec-path") {
                    return Some("this git global option can run a command");
                }
                i += if matches!(a, "-C" | "--git-dir" | "--work-tree" | "--namespace") {
                    2
                } else {
                    1
                };
            }
            if args.iter().any(|a| t(a).starts_with("--exec")) {
                return Some("`--exec` runs a command");
            }
            None
        }
        "sed" => {
            let mut script_seen = false;
            let mut i = 0;
            while i < args.len() {
                let a = t(&args[i]);
                if a == "--expression"
                    || (a.starts_with('-') && !a.starts_with("--") && a.contains('e'))
                {
                    i += 1;
                    if !args.get(i).is_some_and(|s| sed_script_ok(t(s))) {
                        return Some("only `sed -n 'Np'` and plain `s/a/b/` scripts are allowed");
                    }
                    script_seen = true;
                } else if a.starts_with('-') {
                    if a == "-f"
                        || a.starts_with("--file")
                        || (!a.starts_with("--") && a.contains('f'))
                    {
                        return Some("a sed script file cannot be checked");
                    }
                } else if !script_seen {
                    if !sed_script_ok(a) {
                        return Some("only `sed -n 'Np'` and plain `s/a/b/` scripts are allowed");
                    }
                    script_seen = true;
                }
                i += 1;
            }
            None
        }
        "awk" => args
            .iter()
            .any(|a| ["system", "|", "getline"].iter().any(|k| t(a).contains(k)))
            .then_some("awk `system` / `|` / `getline` run commands"),
        "tar" => args
            .iter()
            .any(|a| {
                let a = t(a);
                [
                    "--to-command",
                    "--checkpoint-action",
                    "--use-compress-program",
                    "--info-script",
                    "--new-volume-script",
                    "--rsh-command",
                ]
                .iter()
                .any(|k| a.starts_with(k))
                    || (a.starts_with('-') && !a.starts_with("--") && a.contains(['I', 'F']))
            })
            .then_some("this tar option runs a command"),
        "find" => args
            .iter()
            .any(|a| matches!(t(a), "-exec" | "-execdir" | "-ok" | "-okdir"))
            .then_some("`find -exec` runs a command"),
        "rg" => args
            .iter()
            .any(|a| t(a).starts_with("--pre") || t(a).starts_with("--hostname-bin"))
            .then_some("`rg --pre` runs a command"),
        "sort" => args
            .iter()
            .any(|a| t(a).starts_with("--compress-program"))
            .then_some("`sort --compress-program` runs a command"),
        "cargo" => args
            .iter()
            .any(|a| t(a).starts_with("--config"))
            .then_some("`cargo --config` can set a command-running config"),
        "gh" => args
            .first()
            .is_some_and(|a| matches!(t(a), "alias" | "extension"))
            .then_some("`gh alias` / `gh extension` run commands"),
        "npm" | "pnpm" => args
            .first()
            .is_some_and(|a| matches!(t(a), "exec" | "x" | "explore" | "dlx"))
            .then_some("`npm exec` runs arbitrary packages"),
        _ => None,
    }
}

/// Judge one simple command. The command word must be a bare literal (no quote,
/// no backslash) and be in [`ALLOW`], a script-file runner, or a relative path.
fn check_cmd(words: &[Word]) -> Result<(), String> {
    let Some(ci) = words.iter().position(|w| !is_assignment(w)) else {
        return Ok(());
    };
    let w = &words[ci];
    if w.quoted {
        return Err(refuse(
            "quoted or escaped command word",
            "write the command name bare, without quotes or backslashes",
        ));
    }
    let name = w.text.rsplit('/').next().unwrap_or("");
    let args = &words[ci + 1..];
    if is_python(name) || RUNNERS.contains(&name) {
        // Only `<interpreter> <script-file> ...` (python also `-I`, `-m <module>`):
        // the first word starting with `-` is refused, no option skipping.
        let mut rest = args;
        if is_python(name) {
            while rest.first().is_some_and(|a| a.text == "-I") {
                rest = &rest[1..];
            }
            if rest.first().is_some_and(|a| a.text == "-m")
                && rest.get(1).is_some_and(|a| !a.text.starts_with('-'))
            {
                return Ok(());
            }
        }
        return match rest.first() {
            Some(a) if !a.text.starts_with('-') => Ok(()),
            _ => Err(refuse(
                &format!("`{}` must be given a script file first", w.text),
                "write the code to a script file and run it as `<interpreter> ./script` \
                 (no -c / -e / stdin / options before the script)",
            )),
        };
    }
    if ALLOW.contains(&name) {
        return match exec_option(name, args) {
            None => Ok(()),
            Some(what) => Err(refuse(
                &format!("`{}`: {what}", w.text),
                "run the inner command as its own simple command",
            )),
        };
    }
    // A relative path is a script / project binary run directly.
    if w.text.contains('/') && !w.text.starts_with('/') && !w.text.starts_with('~') {
        return Ok(());
    }
    Err(refuse(
        &format!("`{}` is not in the command allowlist", w.text),
        "use an allowed command as a simple command, or put the logic in a script file and run that script",
    ))
}

#[allow(unused_assignments)] // end_word! also expands just before `return`
fn scan(cmd: &str) -> Result<(), String> {
    let c: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    let mut word = Word::default();
    let mut in_word = false;
    // Words of the current simple command.
    let mut cur: Vec<Word> = Vec::new();
    let mut after_redirect = false;
    // Heredoc delimiters whose bodies start at the next newline: (delim, strip_tabs).
    let mut pending: Vec<(String, bool)> = Vec::new();

    // Ends the current word (a redirect target is not a command word).
    macro_rules! end_word {
        () => {
            if in_word {
                if after_redirect {
                    after_redirect = false;
                } else {
                    cur.push(std::mem::take(&mut word));
                }
                word = Word::default();
                in_word = false;
            }
        };
    }
    // Ends the current simple command and judges its command word.
    macro_rules! cmd_end {
        () => {
            end_word!();
            check_cmd(&cur)?;
            cur.clear();
        };
    }

    while i < c.len() {
        let ch = c[i];
        match ch {
            '\'' => {
                in_word = true;
                word.quoted = true;
                word.name_quoted |= !word.text.contains('=');
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err(refuse("unterminated quote", "close the quote")),
                        Some('\'') => break,
                        Some(x) => word.text.push(*x),
                    }
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                in_word = true;
                word.quoted = true;
                word.name_quoted |= !word.text.contains('=');
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err(refuse("unterminated quote", "close the quote")),
                        Some('"') => break,
                        Some('$') | Some('`') => {
                            return Err(refuse(
                                "expansion inside double quotes",
                                "write the literal value instead of $VAR / $(...) / backticks",
                            ))
                        }
                        Some('\\') => {
                            i += 1;
                            if let Some(x) = c.get(i) {
                                word.text.push(*x);
                            }
                        }
                        Some(x) => word.text.push(*x),
                    }
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                i += 1;
                match c.get(i) {
                    // Line continuation joins lines; it is not a list separator.
                    Some('\n') => {}
                    Some(x) => {
                        in_word = true;
                        word.quoted = true;
                        word.name_quoted |= !word.text.contains('=');
                        word.name_quoted |= !word.text.contains('=');
                        word.text.push(*x);
                    }
                    None => {
                        return Err(refuse(
                            "dangling backslash",
                            "remove the trailing backslash",
                        ))
                    }
                }
                i += 1;
            }
            '$' | '`' => {
                return Err(refuse(
                    "variable expansion or command substitution",
                    "write the literal value instead of $VAR / ${..} / $(...) / backticks",
                ))
            }
            '{' | '}' => {
                return Err(refuse(
                    "brace expansion or brace group",
                    "list each path explicitly in a simple command (quote a literal '{}')",
                ))
            }
            '(' | ')' => {
                return Err(refuse(
                    "subshell, function definition or process substitution",
                    "run each command as its own simple command joined by &&",
                ))
            }
            ';' => {
                return Err(refuse(
                    "`;` list",
                    "join the commands with && (or issue separate calls)",
                ))
            }
            '#' if !in_word => {
                return Err(refuse("comment", "remove the comment from the command"))
            }
            ' ' | '\t' => {
                end_word!();
                i += 1;
            }
            '\n' => {
                end_word!();
                if pending.is_empty() {
                    // Trailing newlines are harmless; a command after one is a list.
                    if c[i..].iter().all(|x| x.is_whitespace()) {
                        cmd_end!();
                        cmd_end!();
                        return Ok(());
                    }
                    return Err(refuse(
                        "newline-separated list",
                        "join the commands with && (or issue separate calls)",
                    ));
                }
                i += 1;
                for (delim, strip) in std::mem::take(&mut pending) {
                    loop {
                        if i >= c.len() {
                            return Err(refuse("unterminated heredoc", "terminate the heredoc"));
                        }
                        let end = c[i..]
                            .iter()
                            .position(|x| *x == '\n')
                            .map_or(c.len(), |p| i + p);
                        let line: String = c[i..end].iter().collect();
                        let line = if strip {
                            line.trim_start_matches('\t')
                        } else {
                            line.as_str()
                        };
                        let done = line == delim;
                        i = (end + 1).min(c.len());
                        if done {
                            break;
                        }
                        if end >= c.len() {
                            return Err(refuse("unterminated heredoc", "terminate the heredoc"));
                        }
                    }
                }
                // The text after the terminator starts a new line: only blanks are fine.
                if c[i..].iter().all(|x| x.is_whitespace()) {
                    cmd_end!();
                    return Ok(());
                }
                return Err(refuse(
                    "command after a heredoc",
                    "put the heredoc command last, joined to earlier ones with &&",
                ));
            }
            '&' => {
                let prev_redirect = i > 0 && (c[i - 1] == '>' || c[i - 1] == '<');
                if c.get(i + 1) == Some(&'&') && !prev_redirect {
                    cmd_end!();
                    i += 2;
                } else if prev_redirect || c.get(i + 1) == Some(&'>') {
                    // `2>&1`, `>&2`, `&>file`: a literal redirect.
                    in_word = true;
                    word.text.push('&');
                    i += 1;
                } else {
                    return Err(refuse(
                        "background `&`",
                        "run it in a plain call and join with &&",
                    ));
                }
            }
            '|' => {
                if c.get(i + 1) == Some(&'|') {
                    return Err(refuse("`||` list", "use && or separate calls"));
                }
                cmd_end!();
                i += 1;
            }
            '<' | '>' => {
                // A leading fd number belongs to the redirect, not to the command.
                if in_word && !word.quoted && word.text.chars().all(|x| x.is_ascii_digit()) {
                    word = Word::default();
                    in_word = false;
                } else {
                    end_word!();
                }
                if c.get(i + 1) == Some(&'(') {
                    return Err(refuse(
                        "process substitution",
                        "write the intermediate result to a file",
                    ));
                }
                if ch == '<' && c.get(i + 1) == Some(&'<') && c.get(i + 2) != Some(&'<') {
                    let mut j = i + 2;
                    let strip = c.get(j) == Some(&'-');
                    if strip {
                        j += 1;
                    }
                    while matches!(c.get(j), Some(' ') | Some('\t')) {
                        j += 1;
                    }
                    let delim = match c.get(j) {
                        Some(&q) if q == '\'' || q == '"' => {
                            let s = j + 1;
                            let Some(e) = c[s..].iter().position(|x| *x == q) else {
                                return Err(refuse("unterminated quote", "close the quote"));
                            };
                            j = s + e + 1;
                            c[s..s + e].iter().collect::<String>()
                        }
                        Some('\\') => {
                            let s = j + 1;
                            let mut e = s;
                            while e < c.len() && !c[e].is_whitespace() && !"|&;<>()".contains(c[e])
                            {
                                e += 1;
                            }
                            j = e;
                            c[s..e].iter().collect::<String>()
                        }
                        _ => {
                            return Err(refuse(
                                "heredoc with an unquoted delimiter",
                                "quote the delimiter (<<'EOF') so the body is literal",
                            ))
                        }
                    };
                    if delim.is_empty() || delim.contains(['$', '`']) {
                        return Err(refuse(
                            "heredoc delimiter",
                            "use a plain quoted word such as <<'EOF'",
                        ));
                    }
                    pending.push((delim, strip));
                    after_redirect = false;
                    i = j;
                } else {
                    // `<`, `<<<`, `>`, `>>`, `>|`: the next word is the redirect target.
                    i += 1;
                    while matches!(c.get(i), Some('<') | Some('>') | Some('|')) {
                        i += 1;
                    }
                    after_redirect = true;
                }
            }
            x => {
                in_word = true;
                word.text.push(x);
                i += 1;
            }
        }
    }
    if !pending.is_empty() {
        return Err(refuse("unterminated heredoc", "terminate the heredoc"));
    }
    cmd_end!();
    Ok(())
}
