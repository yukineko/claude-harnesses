//! A program fed on stdin to a command that is NOT itself an interpreter
//! (backlog a5520049, cb3f42a0; user ruling 2026-12-02 「stdin 経由だけ Deny」,
//! docs/specs/blastguard.md last section).
//!
//! Two row tables, no per-command shape function:
//!
//! * [`EXECUTORS`]: remote or deferred executors (`ssh host`, `docker exec -i`,
//!   `kubectl exec -i`, `at`, ...). Each row says how to find the command the
//!   executor runs (its operand words after `skip` positionals) and which flag
//!   forwards stdin. The stdin text is the program that runs on the remote host /
//!   in the container / from the `at` queue, so a stdin that is not literal text
//!   is Deny, with the same rule (`interpreter-stdin-program-denied`) as
//!   `cat x.sh | sh`; a literal stdin is judged as that shell's body, as
//!   `echo ls | sh` is.
//! * [`INERT`]: heads known never to run their operands. An unknown head with an
//!   interpreter word as its last operand (`cat x.py | foo python`) may be a
//!   wrapper that starts that interpreter, so its stdin is the interpreter's
//!   program. `grep python` etc. are listed here and unchanged.
//!
//! Does NOT prove: executors or runners that are in neither table; an executor
//! reached through an inherited stdin of an enclosing `-c` shell; `ssh` options
//! whose arity is missing from the row (the option's value is then read as the
//! host or command, which widens toward Deny only when it spells an interpreter).

use super::*;

/// One remote / deferred executor. `subs` are the accepted subcommand spellings
/// (empty: the head itself executes). `val_opts` take a separate value word.
/// `stdin_flags` are the (short letters, long names) that forward stdin; both
/// empty means stdin is always forwarded. `skip` positionals (host, container,
/// pod) precede the remote command. `no_stdin_opts` are short letters that make
/// the executor read no program from stdin.
struct Executor {
    head: &'static str,
    subs: &'static [&'static str],
    val_opts: &'static [&'static str],
    stdin_short: &'static str,
    stdin_long: &'static [&'static str],
    skip: usize,
    no_stdin_short: &'static str,
    /// True when no remote command word means the executor's own shell / job
    /// reads stdin (`ssh host`, `at now`); false when stdin is then not forwarded
    /// as a program (`docker exec c` has no command and fails).
    bare_reads_stdin: bool,
}

const EXECUTORS: &[Executor] = &[
    Executor {
        head: "ssh",
        subs: &[],
        val_opts: &[
            "-b", "-c", "-D", "-E", "-e", "-F", "-I", "-i", "-J", "-L", "-l", "-m", "-O", "-o",
            "-p", "-Q", "-R", "-S", "-W", "-w",
        ],
        stdin_short: "",
        stdin_long: &[],
        skip: 1,
        no_stdin_short: "n",
        bare_reads_stdin: true,
    },
    Executor {
        head: "docker",
        subs: &["exec", "container exec"],
        val_opts: &[
            "-e",
            "-u",
            "-w",
            "--env",
            "--env-file",
            "--user",
            "--workdir",
            "--detach-keys",
            "-H",
            "--host",
            "--context",
            "-c",
            "--config",
            "-l",
            "--log-level",
        ],
        stdin_short: "i",
        stdin_long: &["--interactive"],
        skip: 1,
        no_stdin_short: "",
        bare_reads_stdin: false,
    },
    Executor {
        head: "podman",
        subs: &["exec", "container exec"],
        val_opts: &[
            "-e",
            "-u",
            "-w",
            "--env",
            "--env-file",
            "--user",
            "--workdir",
            "--detach-keys",
            "-H",
            "--host",
            "--context",
            "--connection",
            "-c",
        ],
        stdin_short: "i",
        stdin_long: &["--interactive"],
        skip: 1,
        no_stdin_short: "",
        bare_reads_stdin: false,
    },
    Executor {
        head: "nerdctl",
        subs: &["exec", "container exec"],
        val_opts: &[
            "-e",
            "-u",
            "-w",
            "--env",
            "--env-file",
            "--user",
            "--workdir",
            "-n",
        ],
        stdin_short: "i",
        stdin_long: &["--interactive"],
        skip: 1,
        no_stdin_short: "",
        bare_reads_stdin: false,
    },
    Executor {
        head: "kubectl",
        subs: &["exec"],
        val_opts: &[
            "-c",
            "--container",
            "-n",
            "--namespace",
            "-f",
            "--filename",
            "--pod-running-timeout",
            "--context",
            "--kubeconfig",
            "-s",
            "--server",
            "--user",
            "--cluster",
            "--token",
        ],
        stdin_short: "i",
        stdin_long: &["--stdin"],
        skip: 1,
        no_stdin_short: "",
        bare_reads_stdin: false,
    },
    Executor {
        head: "oc",
        subs: &["exec", "rsh"],
        val_opts: &[
            "-c",
            "--container",
            "-n",
            "--namespace",
            "--context",
            "--token",
        ],
        stdin_short: "i",
        stdin_long: &["--stdin"],
        skip: 1,
        no_stdin_short: "",
        bare_reads_stdin: false,
    },
    // `at` / `batch`: the job text is read from stdin unless `-f FILE` names a
    // file or the flag lists / removes / shows jobs.
    Executor {
        head: "at",
        subs: &[],
        val_opts: &["-q", "-f", "-t", "-m"],
        stdin_short: "",
        stdin_long: &[],
        skip: usize::MAX,
        no_stdin_short: "frdlcvVbk",
        bare_reads_stdin: true,
    },
    Executor {
        head: "batch",
        subs: &[],
        val_opts: &["-q", "-f", "-t"],
        stdin_short: "",
        stdin_long: &[],
        skip: usize::MAX,
        no_stdin_short: "frdlcvVbk",
        bare_reads_stdin: true,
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

fn lit(w: &Word) -> Option<&str> {
    literal(w).ok()
}

/// The remote command words of `args` for `ex`, `None` when the executor reads no
/// program from stdin (no subcommand match, stdin not forwarded, an excluded flag).
/// An empty vector is "no command word": the executor's own shell / job.
fn remote_command<'a>(ex: &Executor, args: &'a [Word]) -> Option<Vec<&'a Word>> {
    let mut i = 0;
    // The subcommand words, with option words (and their values) skipped.
    let mut subs_seen: Vec<String> = Vec::new();
    let want = ex
        .subs
        .iter()
        .map(|s| s.split(' ').count())
        .max()
        .unwrap_or(0);
    while subs_seen.len() < want {
        let w = args.get(i)?;
        let t = lit(w)?;
        i += 1;
        if t.starts_with('-') && t.len() > 1 {
            if ex.val_opts.contains(&t) {
                i += 1;
            }
            continue;
        }
        subs_seen.push(t.to_string());
        let joined = subs_seen.join(" ");
        if ex.subs.contains(&joined.as_str()) {
            break;
        }
        if !ex.subs.iter().any(|s| s.starts_with(&joined)) {
            return None;
        }
    }
    if ex.subs.is_empty() {
        i = 0;
    }
    let mut stdin_forwarded = ex.stdin_short.is_empty() && ex.stdin_long.is_empty();
    let mut positionals = 0;
    let mut command: Vec<&Word> = Vec::new();
    let mut after_sep = false;
    while let Some(w) = args.get(i) {
        i += 1;
        let t = lit(w);
        if after_sep || (positionals >= ex.skip && ex.skip != usize::MAX && !is_opt(t)) {
            command.push(w);
            after_sep = true;
            continue;
        }
        match t {
            Some("--") => {
                if positionals >= ex.skip {
                    after_sep = true;
                }
            }
            Some(o) if is_opt(Some(o)) => {
                if let Some(long) = o.strip_prefix("--") {
                    let name = long.split('=').next().unwrap_or(long);
                    if ex
                        .stdin_long
                        .iter()
                        .any(|l| l.trim_start_matches("--") == name)
                    {
                        stdin_forwarded = true;
                    }
                } else if !o.contains('=') {
                    let letters = &o[1..];
                    if letters.chars().any(|c| ex.no_stdin_short.contains(c)) {
                        return None;
                    }
                    if letters.chars().any(|c| ex.stdin_short.contains(c)) {
                        stdin_forwarded = true;
                    }
                }
                if ex.val_opts.contains(&o) {
                    i += 1;
                }
            }
            _ => positionals += 1,
        }
    }
    if ex.skip == usize::MAX {
        command.clear();
    }
    stdin_forwarded.then_some(command)
}

fn is_opt(t: Option<&str>) -> bool {
    t.is_some_and(|t| t.starts_with('-') && t.len() > 1)
}

/// The interpreter a remote command hands its stdin to as the program, or `None`
/// when the command is something else (data on stdin) or runs a file / `-c` text.
fn stdin_interpreter(ex: &Executor, command: &[&Word]) -> Option<(Family, String)> {
    let Some(first) = command.first() else {
        return ex
            .bare_reads_stdin
            .then(|| (Family::Shell, "sh".to_string()));
    };
    // An undetermined command word may be an interpreter: restrictive side.
    let Some(name) = lit(first) else {
        return Some((Family::Shell, "sh".to_string()));
    };
    let base = basename(name);
    let fam = family(base)?;
    for w in &command[1..] {
        match lit(w) {
            Some(t) if t.starts_with('-') && t.len() > 1 => {
                if !t.starts_with("--") && t[1..].contains('c') {
                    return None;
                }
            }
            Some("-") => {}
            Some(_) => return None,
            None => {}
        }
    }
    Some((fam, base.to_string()))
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

/// `foo python`: an unknown head whose last operand is an interpreter word (after
/// optional options) may start that interpreter, which then reads the stdin.
fn unknown_wrapper_interpreter(base: &str, args: &[Word]) -> Option<(Family, String)> {
    if INERT.contains(&base) || EXECUTORS.iter().any(|e| e.head == base) {
        return None;
    }
    let mut found = None;
    for w in args {
        match lit(w) {
            Some(t) if t.starts_with('-') && t.len() > 1 => {}
            Some(t) => {
                if found.is_some() {
                    // A word after the interpreter: its operand, not a bare wrapper.
                    return None;
                }
                found = family(basename(t)).map(|f| (f, basename(t).to_string()));
            }
            None => found = None,
        }
    }
    found
}
