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
//! Command-word allowlist. The aim is no denylist of dangerous options (abbreviations,
//! bundling and aliases always get around one), but some remain today (git `EXEC_LONG` /
//! short options, find / cargo / rg / sort / gh), and known holes are listed in
//! docs/specs/blastguard-policy.md ("既知の穴") with RED tests in
//! tests/allowlist_holes2_red_20261208.rs. An absolute command word is looked up by
//! basename only. Each simple command's first word must be
//! - a word of the static `ALLOW` table (any arguments; `ls`, `condukt`, `cp`, ...);
//! - a word of `TOOLS`, each with its own small allowlist in `judge_tool`: `git` (subcommand
//!   allowlist `GIT_SUB`, no global options but `-C`), `sed` (`-n -E -i` and one `Np` /
//!   `s/a/b/[gIp]` script), `awk` (`-F` / `-v`; program without `system | getline @ >`), `tar`
//!   (t/x/c + f v z j J, `-C`, `--exclude=`), `make` (targets, `-C`, `-jN`, `-k -n -s`),
//!   `find` (no `-exec*` / `-ok*` / `-fprint*`), `npm`/`pnpm` (`test`, `run <name>`, `ci`,
//!   `install`), plus `cargo --config`, `rg --pre`, `sort --compress-program`, `gh alias`;
//! - an interpreter (bash/sh/zsh/dash/ksh/fish/python*/perl/ruby/node) whose FIRST
//!   argument is the script file: any word starting with `-` is refused at once (so no
//!   `-c`, `-e`, `-o posix -c`, stdin `-`), except python `-I` and
//!   `-m pytest|unittest|json.tool|py_compile`; no argument (code on stdin) is refused;
//! - a relative path without `..` (`./x.sh`, `scripts/x.sh`): a script run directly.
//!
//! Inline assignments are allowed only for LC_ALL / LANG / RUST_BACKTRACE / RUST_LOG /
//! NO_COLOR / CARGO_TERM_COLOR. The destination of `cp mv ln install curl wget dd` goes
//! through `exclude::is_protected_path`. Every other word is refused with an advisory:
//! `eval`, `source`, `.`, `alias`, `exec`, `env`, `xargs`, `sudo`, `time`, `command`,
//! loops and other keywords, unknown tools, `zip` / `go` / `rustc`.
//!
//! NOT covered: a relative path that leaves the working directory through a symlink.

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

/// Command words that are safe to run with ANY arguments (a static table; extend it
/// deliberately). Words with an execution surface live in [`judge_tool`] instead, where
/// each one has its own small allowlist of subcommands / options.
#[rustfmt::skip]
const ALLOW: &[&str] = &[
    // shell builtins / trivial
    "cd", "echo", "printf", "true", "false", "test", "[", "exit", "sleep", ":",
    // files and text
    "ls", "cat", "head", "tail", "grep", "egrep", "fgrep", "wc", "uniq", "cut", "tr",
    "mkdir", "rmdir", "rm", "touch", "chmod", "chown", "stat", "du", "df", "diff", "cmp",
    "comm", "paste", "join", "column", "fold", "nl", "tac", "rev", "seq", "shuf", "tree", "file",
    "basename", "dirname", "realpath", "readlink", "pwd", "date", "which", "id", "whoami",
    "uname", "hostname", "printenv", "ps", "kill", "base64", "sha256sum", "sha1sum", "md5sum",
    "xxd", "od", "hexdump", "jq", "yq", "gzip", "gunzip", "zcat", "bzip2", "xz", "unzip",
    // writers: the destination is also judged by the existing protected-path rules
    "cp", "mv", "ln", "install", "tee", "truncate", "dd", "curl", "wget",
    // development tools without their own option table
    "pytest",
    // container tooling (user ruling 2026-12-08: 「docker commandはallowにして」)
    "docker",
    // this harness family
    "condukt", "backlog", "tdd", "fugu-router", "compass", "hypothesis", "overwatch", "blastguard",
    "reviewgate", "propguard", "specguard", "stuckguard", "mutategate", "parallelguard",
    "budgetguard", "autoflow", "ctxrot", "knowledge",
];

/// Words that have a per-word option table in [`judge_tool`] (all others are refused
/// unless in [`ALLOW`]).
const TOOLS: &[&str] = &[
    "git", "sed", "awk", "tar", "make", "find", "npm", "pnpm", "cargo", "rg", "sort", "gh",
];

/// Assignment prefixes that are safe (chosen by name; any other `NAME=` is refused).
const SAFE_ENV: &[&str] = &[
    "LC_ALL",
    "LANG",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "NO_COLOR",
    "CARGO_TERM_COLOR",
];

/// Interpreters: run only a script file (first argument), never code from `-c` / `-e`
/// / stdin. `python*` is matched separately.
const RUNNERS: &[&str] = &[
    "bash", "sh", "zsh", "dash", "ksh", "fish", "perl", "ruby", "node",
];

/// `python -m <module>`: only these modules.
const PY_MODULES: &[&str] = &["pytest", "unittest", "json.tool", "py_compile"];

#[rustfmt::skip]
const GIT_SUB: &[&str] = &[
    "status", "log", "diff", "show", "add", "commit", "restore", "switch", "checkout", "branch",
    "merge", "rebase", "push", "pull", "fetch", "worktree", "stash", "tag", "rev-parse",
    "ls-files", "blame", "cherry-pick", "revert", "reset", "remote", "config", "grep", "clean",
    "mv", "rm", "show-ref", "for-each-ref", "merge-base", "describe", "shortlog", "reflog",
    "notes", "init", "clone", "apply", "am", "format-patch", "interpret-trailers", "hash-object",
    "cat-file",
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

fn t(a: &Word) -> &str {
    a.text.as_str()
}

/// Is `arg` (`--name` or `--name=value`) an abbreviation of, or equal to, the long
/// option `full`? getopt accepts any unique prefix, so every prefix counts.
fn abbrev_of(arg: &str, full: &str) -> bool {
    let name = arg.split('=').next().unwrap_or("");
    name.len() >= 3 && name.starts_with("--") && full.starts_with(name)
}

/// A single short-option cluster (`-xvf`, `xvf` when `bare`) made only of `letters`.
fn cluster_of(arg: &str, letters: &str, bare: bool) -> bool {
    let body = match arg.strip_prefix('-') {
        Some(b) if !b.starts_with('-') => b,
        Some(_) => return false,
        None if bare => arg,
        None => return false,
    };
    !body.is_empty() && body.chars().all(|c| letters.contains(c))
}

/// A safe `sed` script: `Np` / `N,Mp` / `s<d>pat<d>repl<d>flags` (flags `g` `I` `p`).
fn sed_script_ok(sc: &str) -> bool {
    if let Some(body) = sc.strip_suffix('p') {
        return !body.is_empty()
            && body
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
    parts.len() == 3 && parts[2].chars().all(|c| "gIp".contains(c))
}

/// Destination operands of the file-writing words (cp mv ln install: the last operand and
/// `-t`; curl/wget: the output option's value; dd: `of=`). Other words: none.
fn writer_dests<'a>(name: &str, args: &'a [Word]) -> Vec<&'a str> {
    let ops: Vec<&str> = args.iter().map(t).collect();
    let mut out = Vec::new();
    match name {
        "cp" | "mv" | "ln" | "install" => {
            let plain: Vec<&str> = ops
                .iter()
                .copied()
                .filter(|a| !a.starts_with('-'))
                .collect();
            out.extend(plain.last().copied());
            for (i, a) in ops.iter().enumerate() {
                if *a == "-t" {
                    out.extend(ops.get(i + 1).copied());
                }
                out.extend(a.strip_prefix("--target-directory="));
            }
        }
        "curl" | "wget" => {
            for (i, a) in ops.iter().enumerate() {
                if matches!(*a, "-o" | "-O" | "--output" | "--output-document") {
                    out.extend(ops.get(i + 1).copied());
                }
                out.extend(
                    a.strip_prefix("--output=")
                        .or(a.strip_prefix("--output-document=")),
                );
                if let Some(v) = a.strip_prefix("-o").or(a.strip_prefix("-O")) {
                    if !v.is_empty() && !v.starts_with('-') {
                        out.push(v);
                    }
                }
            }
        }
        "dd" => out.extend(ops.iter().filter_map(|a| a.strip_prefix("of="))),
        _ => {}
    }
    out
}

/// The per-word allowlist of the words in [`TOOLS`]: `Some(what)` = refuse. Anything
/// not listed here is refused. Some arms still carry a denylist of exec options (git
/// `EXEC_LONG` / short options, find, cargo, rg, sort, gh) — those are known to leak via
/// abbreviations / aliases (see docs/specs/blastguard-policy.md "既知の穴").
fn judge_tool(name: &str, args: &[Word]) -> Option<&'static str> {
    match name {
        "git" => {
            let mut i = 0;
            while let Some(a) = args.get(i).map(t) {
                match a {
                    "-C" => i += 2,
                    "--no-pager" | "--no-optional-locks" => i += 1,
                    _ => break,
                }
            }
            let sub = args.get(i).map(t)?;
            let rest = &args[i + 1..];
            if sub == "--version" {
                return None;
            }
            if !GIT_SUB.contains(&sub) {
                return Some("this git subcommand is not in the allowlist");
            }
            const EXEC_LONG: &[&str] = &[
                "--exec",
                "--upload-pack",
                "--receive-pack",
                "--extcmd",
                "--sendmail-cmd",
                "--open-files-in-pager",
                "--config-env",
            ];
            if rest
                .iter()
                .any(|a| a.text.starts_with("--") && EXEC_LONG.iter().any(|f| abbrev_of(t(a), f)))
            {
                return Some("this git option runs a command");
            }
            let short_has = |l: char| {
                rest.iter().any(|a| {
                    a.text.starts_with('-') && !a.text.starts_with("--") && a.text.contains(l)
                })
            };
            match sub {
                "rebase"
                    if short_has('x')
                        || short_has('i')
                        || rest.iter().any(|a| abbrev_of(t(a), "--interactive")) =>
                {
                    Some("`git rebase` -x / -i / --exec is not allowed")
                }
                "clone" if short_has('u') => Some("`git clone -u` runs a command"),
                "grep" if short_has('O') => Some("`git grep -O` runs a command"),
                "config"
                    if !rest.first().is_some_and(|a| {
                        matches!(
                            t(a),
                            "--get" | "--get-all" | "--get-regexp" | "--list" | "-l"
                        )
                    }) =>
                {
                    Some("`git config` is read-only here (--get / --list)")
                }
                "reflog"
                    if rest
                        .first()
                        .is_some_and(|a| matches!(t(a), "expire" | "delete")) =>
                {
                    Some("`git reflog expire|delete` is not allowed")
                }
                _ => None,
            }
        }
        "sed" => {
            let mut script = false;
            for a in args {
                let a = t(a);
                if a.starts_with('-') {
                    if !cluster_of(a, "nEi", false) {
                        return Some(
                            "sed allows only -n -E -i and one `Np` / `s/a/b/[gIp]` script",
                        );
                    }
                } else if !script {
                    if !sed_script_ok(a) {
                        return Some("sed allows only `Np` / `N,Mp` / `s/a/b/[gIp]` scripts");
                    }
                    script = true;
                }
            }
            None
        }
        "awk" => {
            let mut i = 0;
            while let Some(a) = args.get(i).map(t) {
                if a == "-F" || a == "-v" {
                    i += 2;
                } else if a.starts_with("-F") {
                    i += 1;
                } else if a.starts_with('-') {
                    return Some("awk allows only -F and -v");
                } else {
                    break;
                }
            }
            let prog = args.get(i).map(t).unwrap_or("");
            ["system", "|", "getline", "@", ">"]
                .iter()
                .any(|k| prog.contains(k))
                .then_some("this awk program can run a command or write a file")
        }
        "tar" => {
            let mut i = 0;
            while i < args.len() {
                let a = t(&args[i]);
                if a == "-C" {
                    i += 1;
                } else if a.starts_with("--exclude=") {
                } else if a.starts_with('-') || i == 0 {
                    // `-xzf` / old-style `xzf`: one of t/x/c plus f v z j J only.
                    if !cluster_of(a, "txcfvzjJ", i == 0) {
                        return Some("tar allows only -t/-x/-c with f v z j J, -C and --exclude=");
                    }
                }
                i += 1;
            }
            None
        }
        "make" => {
            let mut i = 0;
            while i < args.len() {
                let a = t(&args[i]);
                if a == "-C" {
                    i += 1;
                } else if a.starts_with('-') {
                    if !(a.starts_with("-j") && a[2..].chars().all(|c| c.is_ascii_digit()))
                        && !cluster_of(a, "kns", false)
                    {
                        return Some("make allows only target names, -C <dir>, -j N, -k -n -s");
                    }
                } else if a.contains('=') {
                    return Some("make variable assignments can replace the shell");
                }
                i += 1;
            }
            None
        }
        "find" => args
            .iter()
            .any(|a| {
                matches!(t(a), "-exec" | "-execdir" | "-ok" | "-okdir")
                    || t(a).starts_with("-fprint")
                    || t(a).starts_with("-fls")
            })
            .then_some("`find -exec` / -fprint run a command or write a file"),
        "cargo" => args
            .iter()
            .any(|a| t(a).starts_with("--config"))
            .then_some("`cargo --config` can set a command-running config"),
        "rg" => args
            .iter()
            .any(|a| t(a).starts_with("--pre") || t(a).starts_with("--hostname-bin"))
            .then_some("`rg --pre` runs a command"),
        "sort" => args
            .iter()
            .any(|a| abbrev_of(t(a), "--compress-program"))
            .then_some("`sort --compress-program` runs a command"),
        "gh" => args
            .first()
            .is_some_and(|a| matches!(t(a), "alias" | "extension"))
            .then_some("`gh alias` / `gh extension` run commands"),
        "npm" | "pnpm" => {
            let before: Vec<&str> = args.iter().map(t).take_while(|a| *a != "--").collect();
            let ok_sub = match before.first() {
                Some(&"test") | Some(&"ci") | Some(&"install") => true,
                Some(&"run") => before.get(1).is_some_and(|n| !n.starts_with('-')),
                _ => false,
            };
            let bare = before.iter().skip(1).all(|a| !a.starts_with('-'));
            (!(ok_sub && bare))
                .then_some("npm allows only `test`, `run <name>`, `ci`, `install` without options")
        }
        _ => None,
    }
}

/// Judge one simple command. The command word must be a bare literal (no quote,
/// no backslash) and be in [`ALLOW`] / [`TOOLS`], a script-file runner, or a
/// relative path that stays inside the working directory.
fn check_cmd(words: &[Word]) -> Result<(), String> {
    for w in words {
        if !is_assignment(w) {
            break;
        }
        let name = w.text.split('=').next().unwrap_or("");
        if !SAFE_ENV.contains(&name) {
            return Err(refuse(
                &format!("environment assignment `{name}=` before a command"),
                "only LC_ALL / LANG / RUST_BACKTRACE / RUST_LOG / NO_COLOR / CARGO_TERM_COLOR may be \
                 set inline; put anything else in a script file",
            ));
        }
    }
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
    if w.text.contains('/') && w.text.split('/').any(|c| c == "..") {
        return Err(refuse(
            &format!("`{}` leaves the working directory", w.text),
            "run a script that lives inside the working directory",
        ));
    }
    if is_python(name) || RUNNERS.contains(&name) {
        // Only `<interpreter> <script-file> ...` (python also `-I`, `-m <module>`):
        // the first word starting with `-` is refused, no option skipping.
        let mut rest = args;
        if is_python(name) {
            while rest.first().is_some_and(|a| a.text == "-I") {
                rest = &rest[1..];
            }
            if rest.first().is_some_and(|a| a.text == "-m") {
                return match rest.get(1) {
                    Some(m) if PY_MODULES.contains(&t(m)) => Ok(()),
                    _ => Err(refuse(
                        &format!(
                            "`{} -m` allows only pytest, unittest, json.tool, py_compile",
                            w.text
                        ),
                        "write the code to a script file and run that script",
                    )),
                };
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
    if ALLOW.contains(&name) || TOOLS.contains(&name) {
        // Writers: the destination goes through the existing protected-path predicate.
        if let Some(dest) = writer_dests(name, args)
            .into_iter()
            .find(|d| crate::exclude::is_protected_path(d))
        {
            return Err(refuse(
                &format!("`{}` would write the protected path `{dest}`", w.text),
                "protected gate / hook / settings files are edited by the user, not by a command",
            ));
        }
        return match judge_tool(name, args) {
            None => Ok(()),
            Some(what) => Err(refuse(
                &format!("`{}`: {what}", w.text),
                "run the inner command as its own simple command",
            )),
        };
    }
    // A relative path (no `..`, checked above) is a script / project binary run directly.
    if w.text.contains('/') && !w.text.starts_with('/') && !w.text.starts_with('~') {
        return Ok(());
    }
    // A word outside the tables is allowed for now (user ruling 2026-12-08: 「その上で3」 —
    // the allowlist-only mode stopped every session). Only the classes the rulings name stay
    // refused: dynamic execution / nested shells / string-code interpreters / wrappers that
    // run their arguments as another command.
    if RULED_DENY.contains(&name) {
        return Err(refuse(
            &format!("`{}` runs other code or commands (ruled deny class)", w.text),
            "use an allowed command as a simple command, or put the logic in a script file and run that script",
        ));
    }
    if name == "rsync"
        && args
            .iter()
            .any(|a| a.text.starts_with("-e") || a.text.starts_with("--rsh") || a.text.starts_with("--rs"))
    {
        return Err(refuse(
            "`rsync -e` runs a command",
            "use rsync without -e / --rsh as a simple command",
        ));
    }
    Ok(())
}

/// Words refused even though unknown words are otherwise allowed (rulings 2026-12-08:
/// eval / source / alias, nested shells, interpreters that run a code string, and wrappers
/// whose arguments become another command — derivations that cannot be enumerated).
const RULED_DENY: &[&str] = &[
    // sudo / timeout / awk / pwsh are NOT here: user ruling 2026-12-08 「sudoとtimeoutはもどして。
    // そもそもpermissionを通してるコマンドはもどして」 (awk / pwsh are in permissions.allow).
    "eval", "source", ".", "alias", "unalias", "exec", "command", "builtin", "env", "xargs",
    "doas", "su", "sg", "nohup", "time", "nice", "ionice", "setsid", "stdbuf", "taskset",
    "unshare", "chroot", "flock", "script", "watch", "parallel", "busybox", "strace", "ltrace",
    "nsenter", "runuser", "pkexec", "php", "deno", "bun", "lua", "luajit", "rscript", "Rscript",
    "ipython", "irb", "tclsh", "wish", "osascript", "csh", "tcsh", "elvish", "nu", "xonsh",
    "pypy", "pypy3", "jshell", "groovy", "scala", "expect", "socat",
];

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
