//! A program fed on stdin to a command that is NOT itself an interpreter
//! (backlog a5520049, cb3f42a0; user ruling 2026-12-02 「stdin 経由だけ Deny」,
//! docs/specs/blastguard.md last section).
//!
//! Two row tables, no per-command shape function:
//!
//! * [`EXECUTORS`]: remote or deferred executors (`ssh host`, `docker exec -i`,
//!   `kubectl exec -i`, `at`, `conda run`, ...). Each row says how to find the
//!   command the executor runs (options by getopt rules, then `skip` positionals)
//!   and which flag forwards stdin. The stdin text is the program that runs on the
//!   remote host / in the container / from the `at` queue, so a stdin that is not
//!   literal text is Deny, with the same rule (`interpreter-stdin-program-denied`)
//!   as `cat x.sh | sh`; a literal stdin is judged as that shell's body, as
//!   `echo ls | sh` is.
//! * [`INERT`]: heads known never to run their operands. An unknown head with an
//!   interpreter word as an operand (`cat x.py | foo python`) may be a wrapper
//!   that starts that interpreter, so its stdin is the interpreter's program. An
//!   interpreter word that directly follows an option word (`-s bash`,
//!   `--query python`) is taken as that option's value, not as the interpreter.
//!
//! Exception to rules-as-data (docs/specs/blastguard-declarative-rules.md): these
//! tables are Rust, not toml, because the facts extraction cannot read head lists
//! from toml yet. The verdict itself is the toml rule
//! `interpreter-stdin-program-denied`.
//!
//! Does NOT prove: executors or runners in neither table; an executor reached
//! through the inherited stdin of an enclosing `-c` shell; an unknown wrapper
//! whose interpreter follows an option (`foo -x python`); an interpreter option
//! value spelled outside the small value-letter sets below.

use super::*;

/// One remote / deferred executor. `subs` are the accepted subcommand spellings
/// (empty: the head itself executes). `val_short` / `val_long` take a value (getopt:
/// a clustered letter takes the rest of the word). Both `stdin_*` empty means stdin
/// is always forwarded. `skip` positionals (host, container, pod) precede the
/// command; `dashdash` makes `--` start the command (`kubectl exec p -- sh`);
/// `joins` re-splits the words as the remote shell does (`ssh host 'bash -s'`).
struct Executor {
    head: &'static str,
    subs: &'static [&'static str],
    val_short: &'static str,
    val_long: &'static [&'static str],
    stdin_short: &'static str,
    stdin_long: &'static [&'static str],
    no_stdin_short: &'static str,
    skip: usize,
    dashdash: bool,
    joins: bool,
    /// No command word means the executor's own shell / job reads stdin.
    bare_reads_stdin: bool,
}

const BASE: Executor = Executor {
    head: "",
    subs: &[],
    val_short: "",
    val_long: &[],
    stdin_short: "",
    stdin_long: &[],
    no_stdin_short: "",
    skip: 1,
    dashdash: false,
    joins: false,
    bare_reads_stdin: false,
};

const CONTAINER_LONG: &[&str] = &[
    "env",
    "env-file",
    "user",
    "workdir",
    "detach-keys",
    "host",
    "context",
    "config",
    "log-level",
    "connection",
    "index",
    "file",
    "project-name",
    "profile",
];
const KUBE_LONG: &[&str] = &[
    "container",
    "namespace",
    "filename",
    "pod-running-timeout",
    "context",
    "kubeconfig",
    "server",
    "user",
    "cluster",
    "token",
];

const EXECUTORS: &[Executor] = &[
    Executor {
        head: "ssh",
        val_short: "BbcDEeFIiJLlmOoPpQRSWw",
        no_stdin_short: "n",
        joins: true,
        bare_reads_stdin: true,
        ..BASE
    },
    Executor {
        head: "docker",
        subs: &["exec", "container exec"],
        val_short: "euwHcl",
        val_long: CONTAINER_LONG,
        stdin_short: "i",
        stdin_long: &["interactive"],
        ..BASE
    },
    // `compose exec` forwards stdin unless detached; `-T` only drops the tty.
    Executor {
        head: "docker",
        subs: &["compose exec"],
        val_short: "euwHclfp",
        val_long: CONTAINER_LONG,
        ..BASE
    },
    Executor {
        head: "docker-compose",
        subs: &["exec"],
        val_short: "euwfp",
        val_long: CONTAINER_LONG,
        ..BASE
    },
    Executor {
        head: "podman",
        subs: &["exec", "container exec"],
        val_short: "euwHc",
        val_long: CONTAINER_LONG,
        stdin_short: "i",
        stdin_long: &["interactive"],
        ..BASE
    },
    Executor {
        head: "nerdctl",
        subs: &["exec", "container exec"],
        val_short: "euwn",
        val_long: CONTAINER_LONG,
        stdin_short: "i",
        stdin_long: &["interactive"],
        ..BASE
    },
    Executor {
        head: "kubectl",
        subs: &["exec"],
        val_short: "cnfs",
        val_long: KUBE_LONG,
        stdin_short: "i",
        stdin_long: &["stdin"],
        dashdash: true,
        ..BASE
    },
    Executor {
        head: "oc",
        subs: &["exec", "rsh"],
        val_short: "cnfs",
        val_long: KUBE_LONG,
        stdin_short: "i",
        stdin_long: &["stdin"],
        dashdash: true,
        ..BASE
    },
    // `at` / `batch`: the job text is read from stdin unless `-f FILE` names a file
    // or the flag lists / removes / shows jobs (`-v` and `-b` still read stdin).
    Executor {
        head: "at",
        val_short: "qft",
        no_stdin_short: "frdlcV",
        skip: usize::MAX,
        bare_reads_stdin: true,
        ..BASE
    },
    Executor {
        head: "batch",
        val_short: "qft",
        no_stdin_short: "frdlcV",
        skip: usize::MAX,
        bare_reads_stdin: true,
        ..BASE
    },
    // Tool launchers: the words after the subcommand run as a command.
    Executor {
        head: "pyenv",
        subs: &["exec"],
        skip: 0,
        ..BASE
    },
    Executor {
        head: "asdf",
        subs: &["exec"],
        skip: 0,
        ..BASE
    },
    Executor {
        head: "conda",
        subs: &["run"],
        val_short: "np",
        val_long: &["name", "prefix"],
        skip: 0,
        ..BASE
    },
    Executor {
        head: "npm",
        subs: &["exec"],
        val_short: "p",
        val_long: &["package", "workspace"],
        skip: 0,
        dashdash: true,
        ..BASE
    },
];

/// Heads that never run an operand as a command (filters, searchers, package
/// managers, VCS): an interpreter word among their operands is data. A command
/// missing here AND in the runner tables is treated as a possible wrapper.
const INERT: &[&str] = &[
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "ack",
    "sed",
    "awk",
    "gawk",
    "mawk",
    "cut",
    "tr",
    "sort",
    "uniq",
    "head",
    "tail",
    "wc",
    "cat",
    "tee",
    "less",
    "more",
    "bat",
    "jq",
    "yq",
    "echo",
    "printf",
    "which",
    "whereis",
    "type",
    "pgrep",
    "pkill",
    "pidof",
    "man",
    "file",
    "diff",
    "cmp",
    "comm",
    "xxd",
    "od",
    "base64",
    "fmt",
    "fold",
    "column",
    "nl",
    "rev",
    "tac",
    "paste",
    "join",
    "ls",
    "find",
    "git",
    "cargo",
    "make",
    "pip",
    "pip3",
    "brew",
    "apt",
    "apt-get",
    "dnf",
    "yum",
    "npm",
    "yarn",
    "pnpm",
    "gem",
    "conda",
    "mamba",
    "pyenv",
    "asdf",
    "rustup",
    "go",
    "test",
    "[",
    "tput",
    "sha256sum",
    "shasum",
    "md5sum",
    "md5",
    "realpath",
    "dirname",
    "basename",
    "stat",
    "touch",
    "mkdir",
    "cp",
    "mv",
    "ln",
    "chmod",
    "chown",
    "open",
    "pbcopy",
    "tmux",
    "screen",
    "kill",
    "ps",
    "lsof",
    "mdfind",
    "locate",
    "ssh-add",
    "ssh-keygen",
    "scp",
    "rsync",
];

/// Heads that run the command after them without changing its stdin.
const TRANSPARENT: &[&str] = &["exec", "sudo", "doas", "nohup", "command"];

type Words = Vec<Option<String>>;

fn lit(w: &Word) -> Option<&str> {
    literal(w).ok()
}

fn is_opt(t: &str) -> bool {
    t.starts_with('-') && t.len() > 1
}

struct OptFx {
    /// The option's value is the next word.
    next: bool,
    stdin: bool,
    no_stdin: bool,
}

/// One option word `t` of `ex`, read as getopt does: a clustered value letter
/// takes the rest of the word as its value.
fn opt_fx(ex: &Executor, t: &str) -> OptFx {
    let mut fx = OptFx {
        next: false,
        stdin: false,
        no_stdin: false,
    };
    if let Some(long) = t.strip_prefix("--") {
        let (name, has_value) = match long.split_once('=') {
            Some((n, _)) => (n, true),
            None => (long, false),
        };
        fx.stdin = ex.stdin_long.contains(&name);
        fx.next = !has_value && ex.val_long.contains(&name);
        return fx;
    }
    let letters: Vec<char> = t.chars().skip(1).collect();
    for (n, c) in letters.iter().enumerate() {
        if ex.no_stdin_short.contains(*c) {
            fx.no_stdin = true;
        }
        if ex.val_short.contains(*c) {
            fx.next = n + 1 == letters.len();
            break;
        }
        if ex.stdin_short.contains(*c) {
            fx.stdin = true;
        }
    }
    fx
}

/// The command words of `args` for `ex`, `None` when the executor reads no program
/// from stdin (subcommand not matched, stdin not forwarded, an excluded flag).
/// An empty vector is "no command word": the executor's own shell / job.
fn remote_command(ex: &Executor, args: &[Word]) -> Option<Words> {
    let mut i = 0;
    if !ex.subs.is_empty() {
        let want = ex
            .subs
            .iter()
            .map(|s| s.split(' ').count())
            .max()
            .unwrap_or(0);
        let mut seen: Vec<String> = Vec::new();
        while seen.len() < want {
            let t = lit(args.get(i)?)?;
            i += 1;
            if is_opt(t) {
                if opt_fx(ex, t).next {
                    i += 1;
                }
                continue;
            }
            seen.push(t.to_string());
            let joined = seen.join(" ");
            if ex.subs.contains(&joined.as_str()) {
                break;
            }
            if !ex.subs.iter().any(|s| s.starts_with(&joined)) {
                return None;
            }
        }
    }
    let mut forwarded = ex.stdin_short.is_empty() && ex.stdin_long.is_empty();
    let mut positionals = 0;
    let mut command: Words = Vec::new();
    let mut in_command = false;
    while let Some(w) = args.get(i) {
        i += 1;
        let t = lit(w);
        let opt = t.is_some_and(is_opt);
        if in_command || (positionals >= ex.skip && !opt) {
            in_command = true;
            command.push(t.map(str::to_string));
            continue;
        }
        match t {
            Some("--") => in_command = ex.dashdash || positionals >= ex.skip,
            Some(o) if opt => {
                let fx = opt_fx(ex, o);
                if fx.no_stdin {
                    return None;
                }
                forwarded |= fx.stdin;
                i += usize::from(fx.next);
            }
            _ => positionals += 1,
        }
    }
    if ex.joins {
        command = command
            .into_iter()
            .flat_map(|w| match w {
                Some(s) => s.split_whitespace().map(|p| Some(p.to_string())).collect(),
                None => vec![None],
            })
            .collect();
    }
    forwarded.then_some(command)
}

/// Drop leading transparent heads (`exec`, `sudo -u x`, ...) and their options.
fn strip_transparent(mut words: &[Option<String>]) -> &[Option<String>] {
    while let Some(Some(first)) = words.first() {
        let b = basename(first);
        if !TRANSPARENT.contains(&b) {
            break;
        }
        words = &words[1..];
        while let Some(Some(o)) = words.first() {
            if !is_opt(o) {
                break;
            }
            let takes = matches!(b, "sudo" | "doas") && matches!(o.as_str(), "-u" | "-g" | "-h");
            words = &words[if takes { 2.min(words.len()) } else { 1 }..];
        }
    }
    words
}

/// Whether an interpreter of `fam` given `rest` (the words after its name) reads
/// its program from stdin: `-s` / `-` / no operand, not `-c` / `-e` / `-m` / a
/// script operand. Operands after `-s` or `--` are arguments of the stdin program.
fn reads_stdin(fam: Family, rest: &[Option<String>]) -> bool {
    let (cmd_letters, val_letters) = match fam {
        Family::Shell => ("c", "oO"),
        Family::Python => ("cm", "WX"),
        Family::PerlLike => ("eEmM", ""),
        Family::Node => ("ep", "r"),
    };
    let (mut s_seen, mut after_dd, mut i) = (false, false, 0);
    while let Some(w) = rest.get(i) {
        i += 1;
        let Some(t) = w.as_deref() else { continue };
        if t == "-" {
            return true;
        }
        if after_dd || !is_opt(t) {
            return s_seen;
        }
        if t == "--" {
            after_dd = true;
        } else if let Some(long) = t.strip_prefix("--") {
            i += usize::from(matches!(long, "rcfile" | "init-file"));
        } else {
            let letters: Vec<char> = t.chars().skip(1).collect();
            for (n, c) in letters.iter().enumerate() {
                if cmd_letters.contains(*c) {
                    return false;
                }
                if matches!(fam, Family::Shell) && *c == 's' {
                    s_seen = true;
                }
                if val_letters.contains(*c) {
                    i += usize::from(n + 1 == letters.len());
                    break;
                }
            }
        }
    }
    true
}

/// The interpreter a command hands its stdin to as the program, or `None` when the
/// command is something else (data on stdin) or runs a file / `-c` text.
fn stdin_interpreter(ex: &Executor, command: &[Option<String>]) -> Option<(Family, String)> {
    let words = strip_transparent(command);
    let Some(first) = words.first() else {
        return (ex.bare_reads_stdin && command.is_empty())
            .then(|| (Family::Shell, "sh".to_string()));
    };
    // An undetermined command word may be an interpreter: restrictive side.
    let Some(name) = first.as_deref() else {
        return Some((Family::Shell, "sh".to_string()));
    };
    let base = basename(name);
    let fam = family(base)?;
    reads_stdin(fam, &words[1..]).then(|| (fam, base.to_string()))
}

/// The verdict of a non-interpreter head. `Allow` when it is neither a listed
/// executor reading stdin as a program nor a possible wrapper of an interpreter.
#[allow(clippy::too_many_arguments)]
pub(super) fn judge_head(
    text: &str,
    commands: &[SimpleCommand],
    idx: usize,
    cmd: &SimpleCommand,
    base: &str,
    args: &[Word],
    depth: usize,
    judge: &Probes<'_>,
) -> Decision {
    match base {
        "eval" if !args.is_empty() => {
            return determined_eval_program(text, args, judge)
                .unwrap_or_else(|| undetermined("`eval` runs shell code built at run time"))
        }
        "builtin" => return determined_builtin_eval(text, args, judge).unwrap_or(Decision::Allow),
        _ => {}
    }
    let target = EXECUTORS
        .iter()
        .filter(|ex| ex.head == base)
        .find_map(|ex| remote_command(ex, args).and_then(|c| stdin_interpreter(ex, &c)))
        .or_else(|| unknown_wrapper_interpreter(base, args));
    let Some((fam, name)) = target else {
        return Decision::Allow;
    };
    match cmd.stdin.clone() {
        StdinSource::Inherited => Decision::Allow,
        StdinSource::Literal(body) => {
            if piped_by_compound_stage(text, commands, idx, cmd) {
                return compound_fed_body(fam, &name, &body, depth, judge);
            }
            literal_body(fam, &name, &body, depth, judge)
        }
        src @ (StdinSource::FromCommand | StdinSource::File(_) | StdinSource::Fd(_))
            if !(matches!(src, StdinSource::FromCommand)
                && fed_by_echo_or_printf(text, commands, idx, cmd)) =>
        {
            crate::detect::interpreter::judge_stdin_program_denied(format!(
                "`{base}` hands its stdin to `{name}` as the program, from {} — blastguard \
cannot judge what it would do (Table B.5)",
                stdin_phrase(&src)
            ))
        }
        src => undetermined(format_args!(
            "`{base}` hands its stdin to `{name}` as the program, from {}",
            stdin_phrase(&src)
        )),
    }
}

/// `foo python`: an unknown head with an interpreter word among its operands may
/// start that interpreter, which then reads the stdin. A word right after an
/// option word is that option's value (`-s bash`), not the interpreter.
fn unknown_wrapper_interpreter(base: &str, args: &[Word]) -> Option<(Family, String)> {
    if INERT.contains(&base) || EXECUTORS.iter().any(|e| e.head == base) {
        return None;
    }
    let words: Words = args.iter().map(|w| lit(w).map(str::to_string)).collect();
    wrapper_words_interpreter(base, &words)
}

/// Whether option word `p` can leave its value to the NEXT word. A glued value
/// (`-c3`, `-o0`, `--class=x`) or a short cluster (`-qn`) already carries or
/// hides its value, so the next word may be the wrapped command: not skipping it
/// is the restrictive side (backlog e2cbd402).
fn opt_may_take_next_word(p: &str) -> bool {
    if !is_opt(p) || p == "--" {
        return false;
    }
    match p.strip_prefix("--") {
        Some(long) => !long.contains('='),
        None => p.chars().count() == 2,
    }
}

/// The word-level core of [`unknown_wrapper_interpreter`], shared with the `-c` payload reader
/// ([`simple_reads_stdin_shell`]) so a pipe-fed `taskset 1 sh` and a payload `script -c
/// 'taskset 1 sh'` skip wrappers (and their positional operands) the same way (backlog e2cbd402).
fn wrapper_words_interpreter(base: &str, words: &[Option<String>]) -> Option<(Family, String)> {
    if implicit_shell_launcher(base, words) {
        return Some((Family::Shell, "sh".to_string()));
    }
    (0..words.len()).find_map(|j| {
        let t = words[j].as_deref()?;
        let after_opt = j > 0
            && words[j - 1]
                .as_deref()
                .is_some_and(opt_may_take_next_word);
        if is_opt(t) || after_opt {
            return None;
        }
        let b = basename(t);
        // A launcher behind another wrapper (`setsid script`, `unshare su`,
        // `runuser -u U -- script`) starts the shell it implies.
        if implicit_shell_launcher(b, &words[j + 1..]) {
            return Some((Family::Shell, "sh".to_string()));
        }
        let fam = family(b)?;
        reads_stdin(fam, &words[j + 1..]).then(|| (fam, b.to_string()))
    })
}

/// Words that only prefix the command they run (skipped when reading a
/// `-c` payload's simple command).
const PAYLOAD_PREFIXES: &[&str] = &[
    "env", "nohup", "exec", "setsid", "command", "builtin", "time", "nice", "unshare",
];

/// True when one simple command (`parts`) is a shell reading stdin as its
/// program, or a launcher that implies one.
fn simple_reads_stdin_shell(parts: &[Option<String>]) -> bool {
    let mut i = 0;
    while let Some(w) = parts.get(i) {
        let Some(t) = w.as_deref() else { return true };
        let b = basename(t);
        if PAYLOAD_PREFIXES.contains(&b) || is_opt(t) || t.contains('=') {
            i += 1;
            continue;
        }
        let rest = parts.get(i + 1..).unwrap_or(&[]);
        if implicit_shell_launcher(b, rest) {
            return true;
        }
        if let Some(f) = family(b) {
            return reads_stdin(f, rest);
        }
        // An unknown wrapper (`taskset 1 sh`, `timeout 5 sh`): the same scan as the pipe path.
        return !INERT.contains(&b)
            && !EXECUTORS.iter().any(|e| e.head == b)
            && wrapper_words_interpreter(b, rest).is_some();
    }
    false
}

/// A `-c` payload (a command list) that holds any simple command which is a
/// stdin-reading shell. A payload with no command word at all is not
/// determinable and counts as one (restrictive side).
///
/// The payload is read by the same shell parser an `sh -c` payload goes through
/// (`policy_commands`), so quote removal (`"sh"`, `s""h`) and compound bodies
/// (`if true; then sh; fi`) are seen: every simple command found anywhere in the
/// payload is judged. A payload the parser cannot read is treated as a shell
/// (restrictive; backlog ab099bd0).
fn payload_reads_stdin_shell(c: &str) -> bool {
    let env = crate::project_policy::hook_env("");
    let Ok(cmds) = crate::detect::expand::policy_commands(c, &env) else {
        return true;
    };
    if cmds.is_empty() {
        return true;
    }
    cmds.iter().any(|cmd| {
        let parts: Words = cmd
            .argv
            .iter()
            .map(|w| match w {
                crate::detect::expand::WordVal::Known(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        parts.is_empty() || simple_reads_stdin_shell(&parts)
    })
}

/// The `-c` command string of a launcher option list: `Some(Some(s))` literal,
/// `Some(None)` present but not literal, `None` no `-c` / `--command`.
fn launcher_dash_c(words: &[Option<String>]) -> Option<Option<String>> {
    for (i, w) in words.iter().enumerate() {
        let Some(t) = w.as_deref() else { continue };
        if t == "--" {
            return None;
        }
        if let Some(long) = t.strip_prefix("--") {
            if long == "command" {
                return Some(words.get(i + 1).cloned().flatten());
            }
            if let Some(v) = long.strip_prefix("command=") {
                return Some(Some(v.to_string()));
            }
            continue;
        }
        if !is_opt(t) {
            continue;
        }
        let letters = &t[1..];
        if let Some(p) = letters.find('c') {
            let rest = &letters[p + 1..];
            if rest.is_empty() {
                return Some(words.get(i + 1).cloned().flatten());
            }
            return Some(Some(rest.to_string()));
        }
    }
    None
}

/// Launchers whose implicit command is the user's shell (review 43c6 N1):
/// `script` with no command (`script`, `script -q FILE`, `script -c sh FILE`),
/// `runuser`/`su` with no command (`runuser -u U`, `runuser -l U`, `su U`) or
/// `-c <shell>`. That shell reads the piped stdin like a bare `sh` does.
fn implicit_shell_launcher(base: &str, words: &[Option<String>]) -> bool {
    if !matches!(base, "script" | "runuser" | "su") {
        return false;
    }
    if let Some(cmd) = launcher_dash_c(words) {
        // A command string that is a stdin-reading shell; a non-literal one
        // is undetermined, so the restrictive side.
        let Some(c) = cmd else { return true };
        return payload_reads_stdin_shell(&c);
    }
    // No command string: count positional operands (value options skipped).
    let val: &str = match base {
        "script" => "IOBEmT",
        "runuser" => "ugGsw",
        _ => "gsw",
    };
    let mut pos = 0usize;
    let mut i = 0;
    let mut dd = false;
    while let Some(w) = words.get(i) {
        i += 1;
        let Some(t) = w.as_deref() else {
            pos += 1;
            continue;
        };
        if dd || !is_opt(t) {
            pos += 1;
        } else if t == "--" {
            dd = true;
        } else if !t.starts_with("--") {
            let letters: Vec<char> = t.chars().skip(1).collect();
            if let Some(n) = letters.iter().position(|c| val.contains(*c)) {
                if n + 1 == letters.len() {
                    i += 1;
                }
            }
        }
    }
    match base {
        // util-linux: one operand is the typescript file; BSD: file then command.
        "script" => pos <= 1,
        // `runuser -u USER cmd…` runs cmd; `-l USER` / `USER` start a login shell.
        "runuser" if words.iter().flatten().any(|t| t == "-u" || t == "--user") => pos == 0,
        _ => pos <= 1,
    }
}
