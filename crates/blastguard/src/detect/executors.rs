//! Programs that EXECUTE text they are handed, but are neither a shell
//! ([`super::is_shell`]) nor a code interpreter ([`super::is_code_interpreter`]).
//!
//! daf7611b: every one of these reached `Allow` unexamined, because no rule arm
//! matched their command word and the text they run was just an operand:
//!
//! * `awk 'BEGIN{system("rm -rf ~/x")}'` — awk's `system()`, and its `|`
//!   pipes to/from a command, hand a string to `sh -c`.
//! * `git -c core.pager="rm -rf ~/x" log` — a family of git config keys are
//!   command lines git runs through the shell (pager, editor, ssh command,
//!   `!`-aliases, credential helpers, diff/merge drivers, …).
//! * `env -S "rm -rf ~/x"` — `-S`/`--split-string` splits ONE operand into a
//!   command line and execs it. The operand is a quoted multi-word string, which
//!   is exactly what [`super::command_candidates`] refuses to read as a command
//!   word, so the only way to see it is to extract it here.
//!
//! The rule is the one the shell `-c` arm already follows: where the text is a
//! shell command, extract it and hand it to [`super::analyze_shell_payload`]
//! (so a recognisable `rm -rf` is a Deny); where the executed text is
//! assembled at run time and is not on the command line, that is "could not
//! analyse" and resolves to Ask (CLAUDE.md §3), never to Allow.

use super::payload::shell_word_token_span;
use super::{
    analyze_shell_payload, depth_exhausted, faithful_tail, first_shell_word, git_verdict,
    is_assignment, is_code_interpreter, is_shell, is_short_flag, payloads_after, quote_aware_words,
    unknown_verb_protected_ask, unquote_literal_value, word_separators_lost, Ctx, VerdictAcc,
    MAX_SHELL_DEPTH,
};
use crate::facts::executors::{
    self as xf, ExecutorsFacts, PAYLOAD_ASK, PAYLOAD_CLEAR, PAYLOAD_DENY,
};
use crate::model::Decision;

// ------------------------------------------------------- facts -> rules ------

/// Fold a re-analysed inner command's result into the facts as a word
/// (`exec.payload`) plus its reason; the word carries no decision of its own.
fn note_payload(facts: &mut ExecutorsFacts, inner: &Decision) {
    match inner {
        Decision::Allow => facts.note_payload(PAYLOAD_CLEAR, String::new()),
        Decision::Ask(why) => facts.note_payload(PAYLOAD_ASK, why.clone()),
        Decision::Deny(why) => facts.note_payload(PAYLOAD_DENY, why.clone()),
    }
}

/// What one executor sub-analysis found: either another analysis's verdict (which
/// is composed, not authored here), or a class this module observed together with
/// the names it mentions. The sentence for an observed class belongs to the rule
/// in `rules/executors.toml`, never to this module.
enum Found {
    Verdict(Decision),
    Observed {
        class: &'static str,
        name: String,
        arg: String,
    },
}

impl Found {
    fn observed(class: &'static str, name: impl Into<String>, arg: impl Into<String>) -> Self {
        Found::Observed {
            class,
            name: name.into(),
            arg: arg.into(),
        }
    }
}

/// Fold a [`Found`] into the facts.
fn note_found(facts: &mut ExecutorsFacts, found: &Found) {
    match found {
        Found::Verdict(d) => note_payload(facts, d),
        Found::Observed { class, name, arg } => {
            facts.note_class_arg(class, name.clone(), arg.clone());
        }
    }
}

/// Evaluate `facts` with the bundled executors rules and record the outcome for
/// shadow composition. Anything the rules do not decide is an Ask, never an
/// Allow. Every conclusion of this module comes from here: the code around it
/// only extracts facts.
fn judge(facts: &ExecutorsFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Executors);
    let (outcome, rule_id) = rules.evaluate_executors(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "an executor call was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

// ---------------------------------------------------------------- awk -------

/// awk implementations. `busybox awk` reaches here through the exec-wrapper
/// candidate scan.
pub(super) fn is_awk(cmd: &str) -> bool {
    matches!(cmd, "awk" | "gawk" | "mawk" | "nawk")
}

/// Judge an awk invocation by the program text on its command line.
///
/// A program with no shell-reaching construct (`{print $1}`) runs nothing and
/// is `Allow`. A program that reaches the shell has every string literal
/// analysed as a shell command line (Deny wins); a shell-reaching site whose
/// command is not a lone literal is Ask, because what runs is computed at run
/// time. A program supplied only by `-f FILE` is not on the command line; it is
/// treated like `python3 script.py` (the script-file Allow of
/// [`super::analyze_code_interpreter`]).
pub(super) fn analyze_awk(cmd: &str, rest: &[&str], depth: usize, ctx: &Ctx<'_>) -> Decision {
    let mut facts = ExecutorsFacts::new("awk", xf::SITE_AWK);
    for program in awk_programs(rest) {
        awk_program_facts(&mut facts, cmd, &program, depth, ctx);
        if facts.payload_refused() {
            return judge(&facts);
        }
    }
    // awk is also an EDITOR (`awk -i inplace 1 .claude/settings.json`): its
    // file operands go through the same protected-path check every verb
    // without its own arm gets.
    note_payload(&mut facts, &unknown_verb_protected_ask(cmd, rest));
    judge(&facts)
}

/// The inline program texts of an awk invocation, unquoted.
///
/// Options are walked on quote-aware words so a quoted program containing
/// spaces is one word. Value-taking options in separate form (`-F :`, `-v x=1`,
/// `-f prog.awk`) consume their value; `-e`/`--source` (gawk) supply a program.
/// The first plain operand is the program unless `-f`/`-e` already supplied
/// one — after it come input files, which are data.
fn awk_programs(rest: &[&str]) -> Vec<String> {
    let words = quote_aware_words(&rest.join(" "));
    let unquote = |w: &str| first_shell_word(w).unwrap_or_default();
    let mut programs = Vec::new();
    let mut from_file = false;
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if w == "--" {
            if !from_file && programs.is_empty() {
                if let Some(p) = words.get(i + 1) {
                    programs.push(unquote(p));
                }
            }
            break;
        }
        if w.starts_with('-') && w.len() > 1 {
            match w {
                "-f" | "--file" => {
                    from_file = true;
                    i += 2;
                    continue;
                }
                "-e" | "--source" => {
                    if let Some(p) = words.get(i + 1) {
                        programs.push(unquote(p));
                    }
                    i += 2;
                    continue;
                }
                "-F" | "-v" | "-W" | "-i" | "-l" | "--field-separator" | "--assign"
                | "--include" | "--load" => {
                    i += 2;
                    continue;
                }
                _ => {}
            }
            if let Some(p) = w.strip_prefix("--source=") {
                programs.push(unquote(p));
            } else if w.starts_with("--file=") || (w.starts_with("-f") && !w.starts_with("--")) {
                from_file = true;
            }
            i += 1;
            continue;
        }
        if !from_file && programs.is_empty() {
            programs.push(unquote(w));
        }
        break;
    }
    programs
}

/// One lexeme of an awk program. Only what the shell-site scan needs.
#[derive(Debug, PartialEq)]
enum AwkLex {
    Str(String),
    Word(String),
    Op(String),
}

/// Lex an awk program: strings (with escapes resolved), identifiers, and
/// operators. Comments and regular-expression literals are skipped, so a `|`
/// inside `/foo|bar/` is not mistaken for a pipe. A newline is a statement
/// terminator and lexes as `;`.
fn lex_awk(p: &str) -> Vec<AwkLex> {
    let chars: Vec<char> = p.chars().collect();
    let mut out: Vec<AwkLex> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            out.push(AwkLex::Op(";".into()));
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '"' {
            let mut s = String::new();
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    match chars[i + 1] {
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        '/' => s.push('/'),
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        other => {
                            s.push('\\');
                            s.push(other);
                        }
                    }
                    i += 2;
                } else {
                    s.push(chars[i]);
                    i += 1;
                }
            }
            i += 1; // closing quote (or end of an unterminated string)
            out.push(AwkLex::Str(s));
        } else if c == '/' && regex_may_start(out.last()) {
            i += 1;
            while i < chars.len() && chars[i] != '/' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else if c.is_ascii_alphanumeric() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(AwkLex::Word(chars[start..i].iter().collect()));
        } else if c == '|' {
            match chars.get(i + 1) {
                Some('|') => {
                    out.push(AwkLex::Op("||".into()));
                    i += 2;
                }
                Some('&') => {
                    out.push(AwkLex::Op("|&".into()));
                    i += 2;
                }
                _ => {
                    out.push(AwkLex::Op("|".into()));
                    i += 1;
                }
            }
        } else {
            out.push(AwkLex::Op(c.to_string()));
            i += 1;
        }
    }
    out
}

/// A `/` opens a regex unless it follows an operand (identifier, number,
/// string, `)` or `]`), where it is division.
fn regex_may_start(prev: Option<&AwkLex>) -> bool {
    match prev {
        None => true,
        Some(AwkLex::Op(op)) => op != ")" && op != "]" && op != "$",
        Some(_) => false,
    }
}

fn is_op(l: Option<&AwkLex>, ops: &[&str]) -> bool {
    matches!(l, Some(AwkLex::Op(op)) if ops.contains(&op.as_str()))
}

/// What the shell-site scan of one awk program found.
#[derive(Default)]
struct AwkShellSites {
    /// Number of `system(…)` calls and command pipes.
    sites: usize,
    /// The first site whose command is not a lone string literal.
    computed: Option<&'static str>,
}

fn scan_awk_shell_sites(lex: &[AwkLex]) -> AwkShellSites {
    let mut found = AwkShellSites::default();
    let note_computed = |found: &mut AwkShellSites, what: &'static str| {
        if found.computed.is_none() {
            found.computed = Some(what);
        }
    };
    for (i, l) in lex.iter().enumerate() {
        match l {
            AwkLex::Word(w) if w == "system" && is_op(lex.get(i + 1), &["("]) => {
                found.sites += 1;
                // The argument is a lone literal iff `( "…" )`.
                let lone =
                    matches!(lex.get(i + 2), Some(AwkLex::Str(_))) && is_op(lex.get(i + 3), &[")"]);
                if !lone {
                    note_computed(&mut found, "system() with a computed argument");
                }
            }
            AwkLex::Op(op) if op == "|" || op == "|&" => {
                found.sites += 1;
                if matches!(lex.get(i + 1), Some(AwkLex::Word(w)) if w == "getline") {
                    // `"cmd" | getline`: the command is the operand on the left,
                    // and must be a whole literal, not the tail of a
                    // concatenation (`"ls " dir | getline`).
                    let lone = i >= 1
                        && matches!(lex.get(i - 1), Some(AwkLex::Str(_)))
                        && (i < 2 || is_op(lex.get(i - 2), &["(", "{", "}", ";"]));
                    if !lone {
                        note_computed(&mut found, "a computed command piped into getline");
                    }
                } else {
                    // `print … | "cmd"`: the command is on the right and must
                    // be a whole literal. What is PRINTED into it is data the
                    // command reads; when that command is itself a shell or
                    // interpreter, the printed data is the program, and it is
                    // whatever the awk expression computes.
                    match lex.get(i + 1) {
                        Some(AwkLex::Str(cmdline))
                            if lex.get(i + 2).is_none()
                                || is_op(lex.get(i + 2), &[";", "}", ")"]) =>
                        {
                            let head = first_shell_word(cmdline).unwrap_or_default();
                            let head = super::basename(&head);
                            if is_shell(head) || is_code_interpreter(head) {
                                note_computed(
                                    &mut found,
                                    "output piped into a shell/interpreter, which runs it",
                                );
                            }
                        }
                        _ => note_computed(&mut found, "output piped into a computed command"),
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// Extract the facts of one awk program into `facts`: the verdict of every
/// string literal read as a shell command line (`exec.payload`) and whether a
/// shell-reaching site's command is computed at run time (`computed-command`).
fn awk_program_facts(
    facts: &mut ExecutorsFacts,
    cmd: &str,
    program: &str,
    depth: usize,
    ctx: &Ctx<'_>,
) {
    let lex = lex_awk(program);
    let sites = scan_awk_shell_sites(&lex);
    if sites.sites == 0 {
        return;
    }
    if depth >= MAX_SHELL_DEPTH {
        note_payload(facts, &depth_exhausted());
        return;
    }
    // Every literal, not only the site arguments: `x = "rm -rf ~/x"; system(x)`
    // carries its command in a literal that is not the call's argument.
    for l in &lex {
        if let AwkLex::Str(s) = l {
            note_payload(facts, &analyze_shell_payload(s, depth, ctx));
            if facts.payload_refused() {
                return;
            }
        }
    }
    if let Some(what) = sites.computed {
        facts.note_class_arg(
            xf::CLASS_COMPUTED_COMMAND,
            cmd.to_string(),
            what.to_string(),
        );
    }
}

// ---------------------------------------------------------------- git -------

/// How a git config key's value is executed.
enum GitKeyKind {
    /// A shell command line (git runs it via `sh -c`). `bool_ok` keys also
    /// accept a boolean, which runs nothing (`pager.log=false`).
    Shell { bool_ok: bool },
    /// `alias.<name>`: `!cmd` is a shell line, anything else is a git command.
    Alias,
    /// `include.path` / `includeIf.<cond>.path`: pulls in a config FILE, which
    /// can set any key above; its contents are not on the command line.
    Include,
    /// `submodule.<name>.update`: `!cmd` is a shell line; any other value
    /// (`checkout`/`rebase`/`merge`/`none`) names a built-in strategy.
    BangOnly,
}

fn git_key_kind(key: &str) -> Option<GitKeyKind> {
    let shell = Some(GitKeyKind::Shell { bool_ok: false });
    match key {
        "core.pager"
        | "core.editor"
        | "core.sshcommand"
        | "core.askpass"
        | "core.gitproxy"
        | "sequence.editor"
        | "diff.external"
        | "gpg.program"
        | "sendemail.tocmd"
        | "sendemail.cccmd"
        | "uploadpack.packobjectshook"
        | "core.alternaterefscommand"
        | "imap.tunnel"
        | "sendemail.sendmailcmd"
        | "credential.helper" => return shell,
        "core.fsmonitor" => return Some(GitKeyKind::Shell { bool_ok: true }),
        "include.path" => return Some(GitKeyKind::Include),
        _ => {}
    }
    let parts: Vec<&str> = key.split('.').collect();
    let (first, last) = (parts.first().copied()?, parts.last().copied()?);
    match (first, parts.len(), last) {
        ("pager", 2, _) => Some(GitKeyKind::Shell { bool_ok: true }),
        ("alias", 2, _) => Some(GitKeyKind::Alias),
        ("includeif", n, "path") if n >= 3 => Some(GitKeyKind::Include),
        (_, n, _) if n < 3 => None,
        ("submodule", _, "update") => Some(GitKeyKind::BangOnly),
        ("credential", _, "helper")
        | ("trailer", _, "cmd" | "command")
        | ("diff", _, "textconv" | "command")
        | ("merge", _, "driver")
        | ("filter", _, "clean" | "smudge" | "process")
        | ("gpg", _, "program")
        | ("difftool" | "mergetool" | "browser" | "man", _, "cmd")
        | ("remote", _, "uploadpack" | "receivepack") => shell,
        _ => None,
    }
}

fn is_git_bool(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "" | "true" | "false" | "yes" | "no" | "on" | "off" | "1" | "0"
    )
}

/// The command git will run because config `key` (case-folded by the caller)
/// is set to `value`, or `None` when that setting runs nothing: a key that is
/// not command-valued, an empty value (git runs nothing for it), a boolean
/// for a key that also accepts one (`pager.log=false`), a non-`!` alias (a git
/// command line, judged by the `git` arm), and `include.path` (it loads a
/// file; asked about separately by [`judge_git_config`]).
///
/// Used by the git exec-capable ban (`super::git::git_exec_ban`, user ruling
/// 2026-11-07): every setting answered `Some` here is refused outright,
/// whatever the command is.
pub(super) fn git_config_command(key: &str, value: &str) -> Option<String> {
    // A known-safe value for its key ([`is_safe_command_value`]) is the
    // ordinary program, not a command of the caller's choosing (user rulings
    // 2026-11-07: 「false positiveは許可できない」, "Allow known-safe values").
    if is_safe_command_value(key, value) {
        return None;
    }
    match git_key_kind(key)? {
        GitKeyKind::Include => None,
        GitKeyKind::Alias | GitKeyKind::BangOnly => value
            .trim_start()
            .strip_prefix('!')
            .map(|line| line.to_string()),
        GitKeyKind::Shell { bool_ok } => {
            if value.trim().is_empty() || (bool_ok && is_git_bool(value)) {
                None
            } else {
                Some(value.strip_prefix('!').unwrap_or(value).to_string())
            }
        }
    }
}

/// A plain flag word: `-R`, `-FRX`, `--wait`, `--quit-if-one-screen` — no
/// `=value`, nothing the shell would expand or split on.
fn is_plain_flag(w: &str) -> bool {
    let body = w.strip_prefix("--").or_else(|| w.strip_prefix('-'));
    body.is_some_and(|b| {
        b.starts_with(|c: char| c.is_ascii_alphabetic())
            && b.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

/// The FIXED known-safe values of a command-valued git config key (user
/// ruling 2026-11-07, "Allow known-safe values"). True only when the first
/// word of `value` is on the list for `key` and every later word is a plain
/// flag ([`is_plain_flag`]):
///
/// | key | programs |
/// |---|---|
/// | `core.pager`, `pager.<cmd>` | `less`, `more`, `cat`, `delta` |
/// | `core.editor`, `sequence.editor` | `vim`, `vi`, `nvim`, `emacs`, `nano`, `code`, `cursor`, `subl`, `true`, `:` |
/// | `credential.helper`, `credential.<url>.helper` | `osxkeychain`, `store`, `cache`, `manager`, `manager-core` |
/// | `gpg.program` | `gpg`, `gpg2` |
/// | `core.sshcommand` | `ssh` (see below) |
///
/// An editor's later words must be one of the value-less flags `--wait`,
/// `-w`, `-n`, `--new-window`, `-nw`, `--no-window-system` (git appends the
/// file to edit, so a value-taking flag such as `vim -S` / `emacs -l` would
/// run that file as code). `cache` also accepts `--timeout=<digits>`.
///
/// `ssh` additionally accepts digit flags (`-4`, `-6`) and a plain value word
/// after a flag (`ssh -i key`, `ssh -J user@bastion`): letters, digits and
/// `. _ / ~ - @ : ,`, not starting with `-`, optionally after a leading
/// `$HOME/` or `${HOME}/`. A bundle holding `o`, `F`, `I`,
/// `E` or `S` (`-o ProxyCommand=…`, `-F <config>`, a PKCS#11 library, a log
/// file, a control socket) is never safe — those options carry a command,
/// load code, or write a file. Any other key, any
/// unlisted program, `;`, `$`, a backtick, `!`, a quote or an operand makes
/// the value unsafe, and the ban applies.
fn is_safe_command_value(key: &str, value: &str) -> bool {
    let mut words = value.split_whitespace();
    let Some(prog) = words.next() else {
        return false;
    };
    let dots = key.matches('.').count();
    let credential =
        key == "credential.helper" || (key.starts_with("credential.") && key.ends_with(".helper"));
    let progs: &[&str] = if key == "core.pager" || (key.starts_with("pager.") && dots == 1) {
        &["less", "more", "cat", "delta"]
    } else if key == "core.editor" || key == "sequence.editor" {
        &[
            "vim", "vi", "nvim", "emacs", "nano", "code", "cursor", "subl", "true", ":",
        ]
    } else if credential {
        &["osxkeychain", "store", "cache", "manager", "manager-core"]
    } else if key == "gpg.program" {
        &["gpg", "gpg2"]
    } else if key == "core.sshcommand" {
        &["ssh"]
    } else {
        return false;
    };
    if !progs.contains(&prog) {
        return false;
    }
    if key != "core.sshcommand" {
        // `git credential-cache --timeout=<seconds>`: the one `=value` flag
        // accepted, and only with a digits-only value.
        let cache_timeout = |w: &str| {
            credential
                && prog == "cache"
                && w.strip_prefix("--timeout=")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        // An editor is run as `<value> <file>`, so a flag that takes the NEXT
        // word would take git's file: `vim -S`, `emacs -l` / `--script` would
        // source the commit message as code. Editors accept only flags that
        // take no value: wait for the window to close, open a new window,
        // no window system.
        let editor = key == "core.editor" || key == "sequence.editor";
        let editor_flag = |w: &str| {
            matches!(
                w,
                "--wait" | "-w" | "-n" | "--new-window" | "-nw" | "--no-window-system"
            )
        };
        return words.all(|w| {
            if editor {
                editor_flag(w)
            } else {
                is_plain_flag(w) || cache_timeout(w)
            }
        });
    }
    // A value word may start with `$HOME/` / `${HOME}/` (`ssh -i
    // $HOME/.ssh/k`): the expansion is a path, and an expanded value is only
    // split and globbed by the shell, never re-parsed as a command.
    let plain_value = |w: &str| {
        let w = w
            .strip_prefix("$HOME/")
            .or_else(|| w.strip_prefix("${HOME}/"))
            .unwrap_or(w);
        !w.starts_with('-')
            && w.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '.' | '_' | '/' | '~' | '-' | '@' | ':' | ',')
            })
    };
    // ssh short-option bundles (`-4`, `-6`, `-J`, `-vT`, `-p22`): letters and
    // digits only. `o` (an option, e.g. `ProxyCommand`), `F` (a config file),
    // `I` (a PKCS#11 library ssh loads), `E` (a log file ssh writes) and `S`
    // (a control socket path) are never safe.
    let ssh_flag = |w: &str| {
        w.strip_prefix('-')
            .filter(|b| !b.is_empty() && !b.starts_with('-'))
            .is_some_and(|b| b.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    let mut after_flag = false;
    for w in words {
        if ssh_flag(w) || is_plain_flag(w) {
            if !w.starts_with("--") && w[1..].contains(['o', 'F', 'I', 'E', 'S']) {
                return false;
            }
            after_flag = true;
        } else if after_flag && plain_value(w) {
            after_flag = false;
        } else {
            return false;
        }
    }
    true
}

/// Judge the command-valued config set by git's GLOBAL `-c` /
/// `--config-env` options for the duration of this one command.
///
/// `git -c core.pager="rm -rf ~/x" log` runs the pager through `sh -c`; the
/// value is analysed as that shell command line. `--config-env key=VAR` takes
/// the value from the environment, which is not on the command line, so a
/// command-valued key set that way is Ask.
pub(super) fn git_exec_config_verdict(rest: &[&str], depth: usize, ctx: &Ctx<'_>) -> Decision {
    const VALUE_SEPARATE: &[&str] = &[
        "-C",
        "--git-dir",
        "--work-tree",
        "--namespace",
        "--super-prefix",
    ];
    let words = quote_aware_words(&rest.join(" "));
    let mut facts = ExecutorsFacts::new("git", xf::SITE_GIT_CONFIG);
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if w == "--" || !w.starts_with('-') {
            break;
        }
        let (assignment, from_env, step) = if w == "-c" {
            (words.get(i + 1).map(String::as_str), false, 2)
        } else if w == "--config-env" {
            (words.get(i + 1).map(String::as_str), true, 2)
        } else if VALUE_SEPARATE.contains(&w) {
            (None, false, 2)
        } else if let Some(v) = w.strip_prefix("--config-env=") {
            (Some(v), true, 1)
        } else if let Some(v) = w.strip_prefix("-c").filter(|v| !v.is_empty()) {
            (Some(v), false, 1)
        } else {
            (None, false, 1)
        };
        if let Some(a) = assignment {
            let a = first_shell_word(a).unwrap_or_default();
            note_found(&mut facts, &judge_git_config(&a, from_env, depth, ctx));
            if facts.payload_refused() {
                return judge(&facts);
            }
        }
        i += step;
    }
    judge(&facts)
}

/// The first Deny among the argument words of `line` (unquoted) and the
/// single- / double-quoted pieces inside them, each judged as a shell payload.
fn embedded_payload_deny(line: &str, depth: usize, ctx: &Ctx<'_>) -> Option<Decision> {
    if depth + 1 >= MAX_SHELL_DEPTH {
        return None;
    }
    for word in quote_aware_words(line).iter().skip(1) {
        let text = first_shell_word(word).unwrap_or_else(|| word.clone());
        let mut pieces = vec![text.clone()];
        let mut open: Option<(char, usize)> = None;
        for (i, c) in text.char_indices() {
            match open {
                Some((q, start)) if c == q => {
                    pieces.push(text[start..i].to_string());
                    open = None;
                }
                None if c == '"' || c == '\'' => open = Some((c, i + 1)),
                _ => {}
            }
        }
        for p in pieces.iter().filter(|p| !p.trim().is_empty()) {
            let d = analyze_shell_payload(p, depth + 1, ctx);
            if d.is_deny() {
                return Some(d);
            }
        }
    }
    None
}

fn judge_git_config(assignment: &str, from_env: bool, depth: usize, ctx: &Ctx<'_>) -> Found {
    // `-c key` with no `=` sets the boolean `true`: nothing to run.
    let Some((key, value)) = assignment.split_once('=') else {
        return Found::Verdict(Decision::Allow);
    };
    let key = key.trim().to_ascii_lowercase();
    let Some(kind) = git_key_kind(&key) else {
        return Found::Verdict(Decision::Allow);
    };
    if from_env && !matches!(kind, GitKeyKind::Include) {
        return Found::observed(xf::CLASS_GIT_CONFIG_ENV, key, "");
    }
    if depth >= MAX_SHELL_DEPTH {
        return Found::Verdict(depth_exhausted());
    }
    Found::Verdict(match kind {
        GitKeyKind::Include => return Found::observed(xf::CLASS_GIT_CONFIG_INCLUDE, key, ""),
        GitKeyKind::Shell { bool_ok } => {
            if bool_ok && is_git_bool(value) {
                return Found::Verdict(Decision::Allow);
            }
            // `credential.helper=!cmd` is a shell line after the `!`; a bare
            // name is `git credential-<name>`, a path is that program.
            let line = value.strip_prefix('!').unwrap_or(value);
            let whole = analyze_shell_payload(line, depth, ctx);
            if whole.is_deny() {
                whole
            } else {
                // An editor / pager that takes a program as an argument
                // (`emacs --eval "(shell-command \"rm -rf ~\")"`) runs the
                // text it is given: judge each argument, and each quoted
                // piece inside it, as a shell payload too. Only a Deny from
                // such a piece changes the verdict (D git-exec-config-value).
                embedded_payload_deny(line, depth, ctx).unwrap_or(whole)
            }
        }
        GitKeyKind::BangOnly => match value.trim_start().strip_prefix('!') {
            Some(line) => analyze_shell_payload(line, depth, ctx),
            None => Decision::Allow,
        },
        GitKeyKind::Alias => match value.strip_prefix('!') {
            Some(line) => analyze_shell_payload(line, depth, ctx),
            // A non-shell alias expands to a git command line, which the
            // `git` arm judges like any other.
            None => {
                let tokens: Vec<&str> = value.split_whitespace().collect();
                git_verdict(&tokens, None, &[], ctx)
            }
        },
    })
}

// ------------------------------------------------------- exec env vars ------

/// Environment variables whose VALUE a program runs as a command line: git's
/// pager / editors / ssh / askpass / proxy / external diff, the generic
/// `PAGER`/`MANPAGER`/`EDITOR`/`VISUAL` that man, crontab, less and friends
/// honour, and the same mechanism in sudo, the shell's `fc`, gh, kubectl,
/// systemd, git web--browse, less's input preprocessor and ack's pager
/// (`ACK_PAGER`/`ACK_PAGER_COLOR`). `GIT_SSH`,
/// `*_ASKPASS` and `BROWSER` name a program rather than a shell line; judging
/// the value as a shell line is a superset of that.
pub(super) const EXEC_ENV_VARS: &[&str] = &[
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_SEQUENCE_EDITOR",
    "GIT_SSH_COMMAND",
    "GIT_SSH",
    "GIT_EXTERNAL_DIFF",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_PROXY_COMMAND",
    "PAGER",
    "MANPAGER",
    "EDITOR",
    "VISUAL",
    "SUDO_ASKPASS",
    "SUDO_EDITOR",
    "FCEDIT",
    "GH_PAGER",
    "GH_EDITOR",
    "KUBE_EDITOR",
    "SYSTEMD_PAGER",
    "BROWSER",
    "LESSOPEN",
    "LESSCLOSE",
    // ack's pager (ba09708a): "a pager program ... to which ack will send its
    // output". The protected-operand side is `readonly::env_selects_pager`.
    "ACK_PAGER",
    "ACK_PAGER_COLOR",
];

/// Environment variables that make a program LOAD code or configuration from a
/// file or directory: git's global/system config and exec/template dirs (each
/// can set or supply something git runs), the startup file non-interactive
/// bash (`BASH_ENV`) and an interactive POSIX sh (`ENV`) source, and the
/// dynamic loader's preload lists. What runs is in the file, not on the
/// command line, so a non-trivial value is Ask (the `include.path` answer).
const LOAD_ENV_VARS: &[&str] = &[
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_EXEC_PATH",
    "GIT_TEMPLATE_DIR",
    "BASH_ENV",
    "ENV",
    "LD_PRELOAD",
    "DYLD_INSERT_LIBRARIES",
];

/// Builtins / programs whose ARGUMENTS are assignments, so a quoted spelling
/// (`env 'GIT_PAGER=…'`, `export "GIT_PAGER=…"`, `env G"IT_PAGER=…"`) still
/// assigns. In command-prefix position bash requires the name and `=` to be
/// unquoted, so a quoted prefix word is a command name, not an assignment.
const ASSIGNING_COMMANDS: &[&str] = &["env", "export", "declare", "typeset", "local", "readonly"];

/// Commands that EXPORT a bare name (`export GIT_PAGER`), handing the
/// variable's current value — assigned however — to every later program.
const EXPORTING_COMMANDS: &[&str] = &["export", "declare", "typeset", "readonly"];

fn is_watched_env_name(name: &str) -> bool {
    EXEC_ENV_VARS.contains(&name)
        || LOAD_ENV_VARS.contains(&name)
        || name == "GIT_CONFIG_PARAMETERS"
        || name.starts_with("GIT_CONFIG_KEY_")
        || name.starts_with("GIT_CONFIG_VALUE_")
}

/// True when `v` is text the shell still expands at run time (a parameter,
/// command or arithmetic expansion) — its value is not what is written.
fn expands_at_run_time(v: &str) -> bool {
    v.contains('$') || v.contains('`')
}

/// Judge every command-valued environment variable assigned anywhere in `seg`
/// (one segment of `line`).
///
/// 675eb991: leading `NAME=value` words are skipped on the way to the command
/// word, so `GIT_PAGER='rm -rf ~/x' git log` was ALLOW while its twin
/// `git -c core.pager='rm -rf ~/x' log` was a Deny. The scan is
/// position-independent on purpose: the same assignment reaches the program
/// as a command prefix, as an `env NAME=…` operand, through `export NAME=…`
/// earlier on the line, or behind `sudo`/`nohup`. A word in operand position
/// that merely LOOKS like an assignment (`echo PAGER=less`) is judged too —
/// that can only add a verdict, never remove one.
///
/// * A command-valued variable ([`EXEC_ENV_VARS`]): the value is judged as the
///   shell line it is ([`analyze_shell_payload`]); a value that is only known
///   at run time (`"$X"`) is Ask through that same function. A value whose
///   quoting this module cannot resolve to one literal is Ask.
/// * A code/config-loading variable ([`LOAD_ENV_VARS`]): Ask unless the value
///   is empty or `/dev/null`. `ENV` is Ask only for a path-shaped or run-time
///   value: `ENV=production npm start` is overwhelmingly a plain setting, and
///   sh reads `ENV` only when interactive.
/// * `GIT_CONFIG_PARAMETERS`: git's serialised `-c` list (`'k=v' 'k2=v2'`),
///   each entry judged exactly as `git -c k=v` is; an unparseable list, or one
///   that still expands at run time, is Ask.
/// * `GIT_CONFIG_KEY_<n>`/`GIT_CONFIG_VALUE_<n>`: paired by `<n>` within the
///   segment and judged as `git -c key=value`. A key that is not a literal is
///   Ask; a command-valued key whose value is not a literal on this segment is
///   Ask; a value whose key is not on this segment is Ask (the key comes from
///   the environment and may be command-valued).
/// * Quoted assignment words (`env 'GIT_PAGER=…'`, `export "GIT_PAGER=…"`) are
///   read as assignments once an [`ASSIGNING_COMMANDS`] word precedes them.
/// * A watched variable assigned WITHOUT `=` — `printf -v NAME`, `read NAME`,
///   `${NAME:=…}` / `${NAME=…}` — or exported by bare name (`export NAME`)
///   on a line that never assigns it with a literal `NAME=…`: its value is not
///   on the command line, so Ask.
/// * Git's own variables (`GIT_PAGER`, `GIT_EDITOR`, `GIT_SEQUENCE_EDITOR`,
///   `GIT_SSH_COMMAND`, `GIT_SSH`, `GIT_EXTERNAL_DIFF`, `GIT_ASKPASS`,
///   `GIT_PROXY_COMMAND`) and the config entries of `GIT_CONFIG_KEY_<n>`/
///   `GIT_CONFIG_VALUE_<n>` and `GIT_CONFIG_PARAMETERS` get the git exec ban
///   (backlog 3c750df2): Deny whatever they run, unless the value is
///   known-safe for the matching config key ([`is_safe_command_value`]).
pub(super) fn env_exec_var_verdict(seg: &str, line: &str, depth: usize, ctx: &Ctx<'_>) -> Decision {
    let mut facts = ExecutorsFacts::new("env", xf::SITE_ENV_VAR);
    let mut config_keys: Vec<(String, Option<String>)> = Vec::new();
    let mut config_values: Vec<(String, Option<String>)> = Vec::new();
    let words = quote_aware_words(seg);
    let mut assigning_context = false;
    let mut exporting_context = false;
    // Which command bases occurred BEFORE word `i` (see `EarlierBases`),
    // accumulated here so each word's base is computed once — recomputing
    // every earlier word's base per word was quadratic (backlog 3c1a3f35).
    let mut earlier = EarlierBases::default();
    for (i, word) in words.iter().enumerate() {
        let plain = unquote_literal_value(word);
        let head = plain.as_deref().unwrap_or(word.as_str());
        let head_base = head.rsplit('/').next().unwrap_or(head);
        let seen = earlier;
        earlier.note(head_base);
        if let Some(d) = non_equals_assignment(&words, i, seen) {
            note_found(&mut facts, &d);
            if facts.payload_refused() {
                return judge(&facts);
            }
        }
        // `for NAME in V…; do export NAME; …`: the loop header is a binding the
        // segment walk does not hand here, so each literal V is judged as its
        // `NAME='V'` twin (backlog 4c9b5b32 item 38).
        if exporting_context && is_watched_env_name(head) {
            for v in for_loop_literal_values(line, head) {
                let twin = format!("{head}='{}' true", v.replace('\'', r"'\''"));
                let d = env_exec_var_verdict(&twin, &twin, depth, ctx);
                note_found(&mut facts, &Found::Verdict(d));
                if facts.payload_refused() {
                    return judge(&facts);
                }
            }
        }
        if exporting_context && is_watched_env_name(head) && !line_assigns_literally(line, head) {
            facts.note_class(xf::CLASS_EXPORTED_UNASSIGNED, head.to_string());
        }
        let parsed: Option<(String, Option<String>, String)> =
            if let Some((name, raw_value)) = env_assignment(word) {
                Some((
                    name.to_string(),
                    unquote_literal_value(raw_value),
                    raw_value.to_string(),
                ))
            } else if assigning_context {
                plain
                    .as_deref()
                    .and_then(env_assignment)
                    .map(|(n, v)| (n.to_string(), Some(v.to_string()), v.to_string()))
            } else {
                literal_non_equals_value(&words, i).map(|(n, v)| (n, Some(v.clone()), v))
            };
        if ASSIGNING_COMMANDS.contains(&head_base) {
            assigning_context = true;
        }
        if EXPORTING_COMMANDS.contains(&head_base) {
            exporting_context = true;
        }
        let Some((name, value, raw_value)) = parsed else {
            continue;
        };
        let name = name.as_str();
        let verdict = if EXEC_ENV_VARS.contains(&name) {
            match value {
                Some(v) if v.trim().is_empty() => Found::Verdict(Decision::Allow),
                Some(v) => Found::Verdict(match git_env_config_key(name) {
                    Some(key) => git_env_ban_verdict(name, key, &v, depth, ctx),
                    None => {
                        // less's input preprocessor: a leading `|` (or `||`) marks
                        // the value as a command whose output less reads.
                        let payload = if name.starts_with("LESS") {
                            v.trim_start_matches('|').to_string()
                        } else {
                            v
                        };
                        analyze_shell_payload(&payload, depth, ctx)
                    }
                }),
                None => Found::observed(xf::CLASS_EXEC_ENV_UNRESOLVED, name, raw_value.as_str()),
            }
        } else if LOAD_ENV_VARS.contains(&name) {
            match value.as_deref().map(str::trim) {
                Some("" | "/dev/null") => Found::Verdict(Decision::Allow),
                Some(v) if name == "ENV" && !v.contains('/') && !expands_at_run_time(v) => {
                    Found::Verdict(Decision::Allow)
                }
                _ => Found::observed(xf::CLASS_LOAD_ENV, name, raw_value.as_str()),
            }
        } else if name == "GIT_CONFIG_PARAMETERS" {
            git_config_parameters_verdict(value.as_deref(), depth, ctx)
        } else if let Some(n) = name.strip_prefix("GIT_CONFIG_KEY_") {
            config_keys.push((n.to_string(), value));
            continue;
        } else if let Some(n) = name.strip_prefix("GIT_CONFIG_VALUE_") {
            config_values.push((n.to_string(), value));
            continue;
        } else {
            continue;
        };
        note_found(&mut facts, &verdict);
        if facts.payload_refused() {
            return judge(&facts);
        }
    }
    for (n, key) in &config_keys {
        let key = match key {
            Some(k) if !expands_at_run_time(k) => k,
            _ => {
                facts.note_class(xf::CLASS_CONFIG_KEY_UNRESOLVED, n.clone());
                continue;
            }
        };
        let value = config_values
            .iter()
            .rev()
            .find(|(m, _)| m == n)
            .and_then(|(_, v)| v.clone())
            .filter(|v| !expands_at_run_time(v));
        let verdict = match value {
            Some(v) => git_env_config_verdict(
                &format!("GIT_CONFIG_KEY_{n}/GIT_CONFIG_VALUE_{n}"),
                &format!("{key}={v}"),
                depth,
                ctx,
            ),
            // Value unresolvable, or not on this segment at all (it comes from
            // the environment): the `--config-env` case, judged the same way —
            // but reported in this variable's own terms.
            None => match judge_git_config(&format!("{key}="), true, depth, ctx) {
                Found::Verdict(Decision::Allow) => Found::Verdict(Decision::Allow),
                Found::Verdict(Decision::Deny(r)) => Found::Verdict(Decision::Deny(r)),
                _ => Found::observed(xf::CLASS_GIT_CONFIG_KEY_ENV, n.as_str(), key.as_str()),
            },
        };
        note_found(&mut facts, &verdict);
        if facts.payload_refused() {
            return judge(&facts);
        }
    }
    for (n, _) in &config_values {
        if config_keys.iter().any(|(m, _)| m == n) {
            continue;
        }
        facts.note_class(xf::CLASS_CONFIG_VALUE_ORPHAN, n.clone());
    }
    judge(&facts)
}

/// `(NAME, raw value)` when `word` is an unquoted `NAME=…`/`NAME+=…`
/// assignment word.
fn env_assignment(word: &str) -> Option<(&str, &str)> {
    let eq = word.find('=')?;
    let name = word[..eq].strip_suffix('+').unwrap_or(&word[..eq]);
    if !is_assignment(&format!("{name}=")) {
        return None;
    }
    Some((name, &word[eq + 1..]))
}

/// True when `line` contains a literal `NAME=`/`NAME+=` assignment word (whose
/// value [`env_exec_var_verdict`] judges where it stands).
fn line_assigns_literally(line: &str, name: &str) -> bool {
    quote_aware_words(line).iter().any(|w| {
        let plain = unquote_literal_value(w).unwrap_or_else(|| w.clone());
        env_assignment(&plain).is_some_and(|(n, _)| n == name)
    })
}

/// An Ask when `words[i]` assigns a watched variable WITHOUT a `NAME=` word:
/// `printf -v NAME …` / `printf -vNAME …`, `read … NAME`, or a `${NAME:=…}` /
/// `${NAME=…}` default-assignment expansion anywhere in the word.
///
/// `earlier` says whether any of `words[..i]` has the base `printf` / `read`
/// (the base of a word being its unquoted literal value, or the word itself,
/// after its last `/`).
/// The literal value a watched name gets at word `i` from a binding that is not
/// `NAME=` (backlog 4c9b5b32 item 38): `${NAME:=V}` / `${NAME=V}` (this word),
/// `read … NAME … <<< V` (V is this word), `for NAME in … V` (V is this word).
/// The value is then judged exactly like its `NAME=V` twin. A value that is not
/// a literal gives None (the `watched-assign` observation stays as it was).
fn literal_non_equals_value(words: &[String], i: usize) -> Option<(String, String)> {
    let word = words[i].as_str();
    if let Some(pos) = word.find("${") {
        let body = &word[pos + 2..];
        let end = body.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
        let (name, after) = body.split_at(end);
        let raw = after
            .strip_prefix(":=")
            .or_else(|| after.strip_prefix('='))?
            .strip_suffix('}')?;
        if is_watched_env_name(name) {
            return Some((name.to_string(), unquote_literal_value(raw)?));
        }
        return None;
    }
    let value = unquote_literal_value(word)?;
    if i >= 2 && words[i - 1] == "<<<" {
        let start = words[..i - 1].iter().rposition(|w| w == "read")?;
        let name = words[start + 1..i - 1]
            .iter()
            .find(|w| is_watched_env_name(w))?;
        return Some((name.clone(), value));
    }
    let k = words[..i].iter().rposition(|w| w == "for")?;
    let name = words.get(k + 1)?;
    (words.get(k + 2).map(String::as_str) == Some("in")
        && k + 3 <= i
        && !words[k + 3..i].iter().any(|w| w == "do" || w == ";")
        && is_watched_env_name(name))
    .then(|| (name.clone(), value))
}

/// The literal values of every `for NAME in V…` header on the line (up to its
/// `;` / `do`); a value that is not a literal is skipped (it stays the
/// `exported-unassigned` observation).
fn for_loop_literal_values(line: &str, name: &str) -> Vec<String> {
    let words = quote_aware_words(line);
    let mut out = Vec::new();
    for k in 0..words.len() {
        if words[k] != "for"
            || words.get(k + 1).map(String::as_str) != Some(name)
            || words.get(k + 2).map(String::as_str) != Some("in")
        {
            continue;
        }
        for w in &words[k + 3..] {
            let (w, last) = match w.strip_suffix(';') {
                Some(s) => (s, true),
                None => (w.as_str(), false),
            };
            if w == ";" || w == "do" {
                break;
            }
            if let Some(v) = unquote_literal_value(w) {
                out.push(v);
            }
            if last {
                break;
            }
        }
    }
    out
}

fn non_equals_assignment(words: &[String], i: usize, earlier: EarlierBases) -> Option<Found> {
    let word = words[i].as_str();
    let ask = |name: &str, how: &str| Some(Found::observed(xf::CLASS_WATCHED_ASSIGN, name, how));
    let mut rest = word;
    while let Some(pos) = rest.find("${") {
        let body = &rest[pos + 2..];
        let end = body
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(body.len());
        let (name, after) = body.split_at(end);
        if is_watched_env_name(name) && (after.starts_with(":=") || after.starts_with('=')) {
            return ask(name, "a `${NAME:=…}` expansion");
        }
        rest = body;
    }
    let plain = unquote_literal_value(word).unwrap_or_else(|| word.to_string());
    // `printf -v NAME` / `printf -vNAME`.
    if earlier.printf {
        let named = if i > 0 && words[i - 1] == "-v" {
            Some(plain.as_str())
        } else {
            plain.strip_prefix("-v").filter(|n| !n.is_empty())
        };
        if let Some(n) = named.filter(|n| is_watched_env_name(n)) {
            return ask(n, "`printf -v`");
        }
    }
    // `read [opts] NAME…`: any later operand that is a watched name.
    if earlier.read && is_watched_env_name(&plain) {
        return ask(&plain, "`read`");
    }
    None
}

/// Whether a word with the command base `printf` / `read` occurred before the
/// word [`non_equals_assignment`] is looking at.
#[derive(Clone, Copy, Default)]
struct EarlierBases {
    printf: bool,
    read: bool,
}

impl EarlierBases {
    /// Record one more word's base.
    fn note(&mut self, base: &str) {
        self.printf |= base == "printf";
        self.read |= base == "read";
    }
}

/// Judge git's serialised `-c` list as carried by `GIT_CONFIG_PARAMETERS`.
/// `list` is the value already resolved to a literal, or `None` when it could
/// not be.
fn git_config_parameters_verdict(list: Option<&str>, depth: usize, ctx: &Ctx<'_>) -> Found {
    let unparseable = || Found::observed(xf::CLASS_GIT_CONFIG_PARAMETERS, "", "");
    let Some(list) = list else {
        return unparseable();
    };
    if expands_at_run_time(list) {
        return unparseable();
    }
    let mut acc = VerdictAcc::default();
    // The first entry that is an observed class (not a composed verdict). It is
    // reported unless a later entry is a Deny, which short-circuits as before.
    let mut observed: Option<Found> = None;
    for entry in quote_aware_words(list) {
        let Some(assignment) = unquote_literal_value(&entry) else {
            return unparseable();
        };
        match git_env_config_verdict("GIT_CONFIG_PARAMETERS", &assignment, depth, ctx) {
            Found::Verdict(verdict) => {
                if let Some(deny) = acc.record(verdict) {
                    return Found::Verdict(deny);
                }
            }
            found @ Found::Observed { .. } => {
                observed.get_or_insert(found);
            }
        }
    }
    let rest = acc.finish();
    match observed {
        Some(found) if matches!(rest, Decision::Allow | Decision::Ask(_)) => found,
        _ => Found::Verdict(rest),
    }
}

/// The git config key whose value a git environment variable overrides
/// (`GIT_PAGER` is `core.pager`, …), or `None` for a variable git does not
/// read (`PAGER`, `EDITOR`, … stay judged on what they run).
fn git_env_config_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "GIT_PAGER" => "core.pager",
        "GIT_EDITOR" => "core.editor",
        "GIT_SEQUENCE_EDITOR" => "sequence.editor",
        "GIT_SSH_COMMAND" | "GIT_SSH" => "core.sshcommand",
        "GIT_EXTERNAL_DIFF" => "diff.external",
        "GIT_ASKPASS" => "core.askpass",
        "GIT_PROXY_COMMAND" => "core.gitproxy",
        _ => return None,
    })
}

/// A git environment variable set to `value` (backlog 3c750df2): banned like
/// `git -c <key>=<value>` — Deny whatever it runs, unless the value is
/// known-safe for `key` ([`is_safe_command_value`], `GIT_PAGER=less`). When
/// the value is itself refused, that Deny (and any system-harm marker) is
/// returned instead.
fn git_env_ban_verdict(
    name: &str,
    key: &str,
    value: &str,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    if is_safe_command_value(key, value) {
        return Decision::Allow;
    }
    match analyze_shell_payload(value, depth, ctx) {
        Decision::Deny(r) => Decision::Deny(r),
        _ => Decision::deny(super::git::env_exec_ban_reason(&format!("{name}=…"))),
    }
}

/// One `key=value` carried by git's config environment
/// (`GIT_CONFIG_KEY_<n>`/`GIT_CONFIG_VALUE_<n>`, `GIT_CONFIG_PARAMETERS`):
/// judged like `git -c key=value` ([`judge_git_config`]), and banned like it
/// when the setting runs a command ([`git_config_command`]) — Deny whatever
/// that command is (backlog 3c750df2). A Deny from the judgement wins, so its
/// reason survives.
fn git_env_config_verdict(what: &str, assignment: &str, depth: usize, ctx: &Ctx<'_>) -> Found {
    let judged = judge_git_config(assignment, false, depth, ctx);
    if matches!(judged, Found::Verdict(Decision::Deny(_))) {
        return judged;
    }
    let banned = assignment.split_once('=').and_then(|(k, v)| {
        let key = k.trim().to_ascii_lowercase();
        let ext = v.trim_start().to_ascii_lowercase().starts_with("ext::")
            || key.starts_with("url.ext::");
        (ext || git_config_command(&key, v).is_some()).then_some(key)
    });
    match banned {
        Some(key) => Found::Verdict(Decision::deny(super::git::env_exec_ban_reason(&format!(
            "{what} ({key})"
        )))),
        None => judged,
    }
}

// ---------------------------------------------------------------- env -S ----

/// The words from `env -S` / `--split-string`'s operand on — the operand
/// first; for a glued form (`-S'…'`, `--split-string=…`) the in-token
/// remainder spliced in front of the later tokens. `None` without `-S`.
///
/// Walks env's own options only: assignments and flags, with `-u NAME`,
/// `-C DIR` and `-P PATH` consuming their value; the first plain word is the
/// command and ends env's options. Bundled short flags are read getopt-style:
/// once a value-taking letter appears the rest of the token is its value.
fn env_split_string_operand<'a>(rest: &[&'a str]) -> Option<Vec<&'a str>> {
    let glued = |i: usize, inline: &'a str| {
        let mut words = vec![inline];
        words.extend_from_slice(&rest[i + 1..]);
        Some(words)
    };
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i];
        if t.is_empty() || is_assignment(t) {
            i += 1;
            continue;
        }
        match t {
            "-S" | "--split-string" => return Some(rest[i + 1..].to_vec()),
            "-u" | "--unset" | "-C" | "--chdir" | "-P" => {
                i += 2;
                continue;
            }
            "--" => return None,
            _ => {}
        }
        // GNU getopt takes any unambiguous prefix of a long option; `--s` / `--sp` /
        // `--split-str` are all `--split-string` (no other `env` long option starts
        // with `s`). `--u` / `--c` likewise abbreviate `--unset` / `--chdir`.
        if let Some(long) = t.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            if !name.is_empty() && "split-string".starts_with(name) {
                return match value {
                    Some(v) => glued(i, v),
                    None => Some(rest[i + 1..].to_vec()),
                };
            }
            if value.is_none()
                && !name.is_empty()
                && ("unset".starts_with(name) || "chdir".starts_with(name))
            {
                i += 2;
                continue;
            }
        }
        if t.starts_with("--") {
            i += 1;
            continue;
        }
        if is_short_flag(t) && t.len() > 1 {
            for (k, c) in t[1..].char_indices() {
                if matches!(c, 'u' | 'C' | 'P') {
                    break;
                }
                if c == 'S' {
                    let inline = &t[1 + k + 1..];
                    return if inline.is_empty() {
                        Some(rest[i + 1..].to_vec())
                    } else {
                        glued(i, inline)
                    };
                }
            }
            i += 1;
            continue;
        }
        return None;
    }
    None
}

/// The command lines blastguard has always re-analysed for `env -S`: the
/// operand read as shell text ([`env_split_string_operand`]), both off
/// `source` ([`faithful_tail`], newlines kept) and re-joined with one space.
/// These are NOT what env runs — env splits the operand by its own rules
/// ([`env_split_argv`]) — they are kept as extra readings that can only add
/// verdicts, so nothing judged on them before can fall back to Allow.
pub(super) fn env_split_string_payloads(rest: &[&str], source: Option<&str>) -> Vec<String> {
    let Some(words) = env_split_string_operand(rest) else {
        return Vec::new();
    };
    let mut flagged = vec!["-S"];
    flagged.extend_from_slice(&words);
    let mut out = payloads_after(&flagged, 0, None);
    for p in payloads_after(&flagged, 0, source) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Whitespace that separates `env -S` words: GNU's `C_ISSPACE_CHARS` and the
/// `isspace` of FreeBSD/macOS `split_spaces`.
const ENV_SPACE: [char; 6] = [' ', '\t', '\n', '\u{b}', '\u{c}', '\r'];

/// `env -S`'s operand split into argv exactly as GNU coreutils `build_argv`
/// and FreeBSD/macOS `split_spaces` both do it: runs of [`ENV_SPACE`]
/// separate words outside quotes; `'…'` keeps everything but `\\` and `\'`
/// literal; `"…"` and unquoted text take the escapes `\" \# \$ \' \\`,
/// `\f \n \r \t \v`, `\_` (a separator outside `"…"`, a blank inside) and
/// `\c` (ends the string outside `"…"`); a `#` that starts a word ends it.
///
/// `Err` names what blastguard cannot settle by those shared rules: any `$`
/// (`${VAR}` is expanded from env's environment; other `$` forms are errors),
/// an escape outside the list above (GNU rejects it; FreeBSD keeps
/// `\<blank>` literal), `\c` inside `"…"`, a trailing backslash, or an open
/// quote. The caller's rule `env-split-unresolvable` asks there (spec
/// blastguard-comment-collapse-residual R2), but the S4 Table B.5 layer
/// (`ast::b5::env_split_at`) splits `env -S` with this same function and
/// resolves `Err` to Undetermined, and the combined verdict for a `$` operand
/// is Deny in main and subagent mode (spec bg-env-s-99 R1, measured by
/// tests/env_split_dollar_backtick_99_20261228.rs).
pub(crate) fn env_split_argv(s: &str) -> Result<Vec<String>, &'static str> {
    let mut args = Vec::new();
    let mut cur: Option<String> = None;
    let (mut sq, mut dq) = (false, false);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let ch = match c {
            '\'' if !dq => {
                sq = !sq;
                cur.get_or_insert_with(String::new);
                continue;
            }
            '"' if !sq => {
                dq = !dq;
                cur.get_or_insert_with(String::new);
                continue;
            }
            c if !sq && !dq && ENV_SPACE.contains(&c) => {
                args.extend(cur.take());
                continue;
            }
            '#' if cur.is_none() => break,
            '\\' if sq => match chars.peek() {
                Some(&n @ ('\\' | '\'')) => {
                    chars.next();
                    n
                }
                _ => '\\',
            },
            '\\' => match chars.next() {
                Some(n @ ('"' | '#' | '$' | '\'' | '\\')) => n,
                Some('_') if dq => ' ',
                Some('_') => {
                    args.extend(cur.take());
                    continue;
                }
                Some('c') if dq => return Err("`\\c` inside double quotes (env rejects it)"),
                Some('c') => break,
                Some('f') => '\u{c}',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('v') => '\u{b}',
                Some(_) => return Err("an escape env implementations reject or read differently"),
                None => return Err("a trailing backslash (env rejects it)"),
            },
            '$' if !sq => return Err("a `$` (env expands `${VAR}` from its own environment)"),
            c => c,
        };
        cur.get_or_insert_with(String::new).push(ch);
    }
    if sq || dq {
        return Err("an unterminated quote (env rejects it)");
    }
    args.extend(cur);
    Ok(args)
}

/// Whether the shell expands anything in `raw` (a `$` or backquote outside
/// single quotes) before env ever sees the operand.
fn shell_expands(raw: &str) -> bool {
    let (mut sq, mut dq) = (false, false);
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' if !dq => sq = !sq,
            _ if sq => {}
            '"' => dq = !dq,
            '\\' => {
                chars.next();
            }
            '$' | '`' => return true,
            _ => {}
        }
    }
    false
}

/// `arg` as one shell word: bare when it holds only characters the shell
/// leaves alone, otherwise single-quoted.
fn shell_word(arg: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_./=:,@%+-".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// The command line env runs for `-S`: the operand (the shell word starting
/// at `words[0]`, read off `source`) split by [`env_split_argv`], re-quoted
/// word by word, behind `env ` so env's own option and assignment handling is
/// judged again, followed by the later words as shell text. `Err` is the reason
/// word that makes it unresolvable (the Ask's sentence belongs to the rule).
fn env_split_command_line(words: &[&str], source: &str) -> Result<String, String> {
    // `Err` carries only the WHY word; the sentence is the rule's (`{exec.name}`).
    let refuse = |why: &str| why.to_string();
    let Some(span) = shell_word_token_span(words, 0) else {
        return Err(refuse("an unterminated shell quote"));
    };
    let raw = match faithful_tail(Some(source), &words[..span], 0) {
        Some(raw) => raw,
        None if span == 1 => words[0],
        None => return Err(refuse("whitespace the command line no longer shows")),
    };
    if shell_expands(raw) {
        return Err(refuse("a shell expansion"));
    }
    let operand = first_shell_word(raw).unwrap_or_default();
    let argv = env_split_argv(&operand).map_err(refuse)?;
    let mut line = String::from("env");
    for arg in &argv {
        line.push(' ');
        line.push_str(&shell_word(arg));
    }
    if span < words.len() {
        if word_separators_lost(Some(source), words, span) {
            return Err(refuse("whitespace the command line no longer shows"));
        }
        line.push(' ');
        line.push_str(
            &faithful_tail(Some(source), words, span)
                .map_or_else(|| words[span..].join(" "), str::to_string),
        );
    }
    Ok(line)
}

/// What `env -S` runs, read off a parsed command's words for the complex-form gate
/// ([`super::complex`]), the layer that gives `bash -c "$X"` its Deny.
pub(super) enum EnvSplitRead {
    /// This command has no `-S` operand: it is not an `env -S` call site.
    NotSplit,
    /// What runs cannot be determined: a word that is not a literal (`$X`, `$(..)`,
    /// backticks), an operand [`env_split_argv`] cannot split (`$`, an open quote,
    /// a bad escape), or a later word that is not a literal.
    Undetermined,
    /// The command line env builds (each word quoted), to be judged like any line.
    Line(String),
}

/// `words` is the command's argv with `None` for a word whose text is not
/// statically known and `Some(text)` (quotes already removed) otherwise; the
/// second field is the word's raw source text, which stands in for the shape
/// test when the word is not a literal (`-S"$X"`, `-vS$X`).
pub(super) fn env_split_read(words: &[(Option<&str>, &str)]) -> EnvSplitRead {
    let Some(first) = words.first().and_then(|w| w.0) else {
        return EnvSplitRead::NotSplit;
    };
    if first.rsplit('/').next() != Some("env") {
        return EnvSplitRead::NotSplit;
    }
    // A word the text does not determine may be the `-S` flag itself (attached
    // to its operand, or clustered); the shape test reads its raw text.
    let texts: Vec<&str> = words[1..].iter().map(|w| w.0.unwrap_or(w.1)).collect();
    let Some(operand_words) = env_split_string_operand(&texts) else {
        return EnvSplitRead::NotSplit;
    };
    if operand_words.is_empty() {
        return EnvSplitRead::NotSplit;
    }
    // Only the words from `-S` on are what env runs; a non-literal word before
    // it (`env FOO="$HOME" -S ls`) does not change that.
    let from = texts.len() - operand_words.len();
    if words[1 + from..].iter().any(|w| w.0.is_none()) {
        return EnvSplitRead::Undetermined;
    }
    let all = texts;
    let Some(operand_words) = env_split_string_operand(&all) else {
        return EnvSplitRead::Undetermined;
    };
    let Ok(mut argv) = env_split_argv(operand_words[0]) else {
        return EnvSplitRead::Undetermined;
    };
    argv.extend(operand_words[1..].iter().map(|w| (*w).to_string()));
    if argv.is_empty() {
        return EnvSplitRead::NotSplit;
    }
    let line = argv
        .iter()
        .map(|a| shell_word(a))
        .collect::<Vec<_>>()
        .join(" ");
    // A leading option or assignment is env's own: keep `env` in front so the
    // line still reads as env's command.
    if is_assignment(&argv[0]) || argv[0].starts_with('-') {
        EnvSplitRead::Line(format!("env {line}"))
    } else {
        EnvSplitRead::Line(line)
    }
}

/// The verdict for `env -S` / `--split-string`: the command line env really
/// runs ([`env_split_command_line`]; the rule `env-split-unresolvable` asks
/// when it cannot be settled, and for a `$` operand the B.5 layer's Undetermined
/// makes the combined verdict Deny — spec bg-env-s-99 R1), plus the
/// legacy shell-text readings ([`env_split_string_payloads`]). A Deny from
/// any of them outranks an ask. Spec blastguard-comment-collapse-residual R2,
/// backlog e4523bfd: `env -S 'python3 -c "import os # x<NL>os.chmod(…)"'` and
/// its `\n`-escape twin were Allowed on the one-line reading, where the `#`
/// comment swallowed the call; harmless `env -S 'ls   -la'` splits to
/// `ls -la` and stays Allow.
pub(super) fn env_split_string_verdict(
    rest: &[&str],
    source: &str,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Option<Decision> {
    // `None`: this `env` has no `-S` operand, so it is not an executor call site at
    // all (nothing to judge — not an Allow verdict).
    let words = env_split_string_operand(rest)?;
    let mut facts = ExecutorsFacts::new("env", xf::SITE_ENV_SPLIT);
    if !words.is_empty() {
        match env_split_command_line(&words, source) {
            Ok(line) => note_payload(&mut facts, &analyze_shell_payload(&line, depth, ctx)),
            Err(why) => facts.note_class(xf::CLASS_SPLIT_UNRESOLVABLE, why),
        }
        if facts.payload_refused() {
            return Some(judge(&facts));
        }
    }
    for payload in env_split_string_payloads(rest, Some(source)) {
        note_payload(&mut facts, &analyze_shell_payload(&payload, depth, ctx));
        if facts.payload_refused() {
            return Some(judge(&facts));
        }
    }
    Some(judge(&facts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn awk_program_extraction_skips_option_values() {
        assert_eq!(
            awk_programs(&["-F", "'|'", "'{print", "$1}'"]),
            vec!["{print $1}"]
        );
        assert_eq!(awk_programs(&["-F'|'", "'{print}'", "f"]), vec!["{print}"]);
        assert!(awk_programs(&["-f", "prog.awk", "data"]).is_empty());
    }

    #[test]
    fn awk_regex_pipe_is_not_a_shell_site() {
        let lex = lex_awk("/foo|bar/ {print $1 || $2}");
        assert_eq!(scan_awk_shell_sites(&lex).sites, 0);
    }

    #[test]
    fn awk_literal_and_computed_sites() {
        let lit = scan_awk_shell_sites(&lex_awk(r#"BEGIN{system("date")}"#));
        assert_eq!((lit.sites, lit.computed), (1, None));
        let comp = scan_awk_shell_sites(&lex_awk(r#"{system("rm " $1)}"#));
        assert!(comp.computed.is_some());
        let gl = scan_awk_shell_sites(&lex_awk(r#"BEGIN{while(("ls" | getline l) > 0) print l}"#));
        assert_eq!((gl.sites, gl.computed), (1, None));
        let sh = scan_awk_shell_sites(&lex_awk(r#"{print $1 | "sh"}"#));
        assert!(sh.computed.is_some());
        let sort = scan_awk_shell_sites(&lex_awk(r#"{print $1 | "sort"}"#));
        assert_eq!((sort.sites, sort.computed), (1, None));
    }

    #[test]
    fn env_split_argv_follows_env_rules() {
        let ok = |s: &str| env_split_argv(s).unwrap();
        assert_eq!(ok("ls   -la"), ["ls", "-la"]);
        assert_eq!(ok("a\tb\nc"), ["a", "b", "c"]);
        assert_eq!(
            ok(r#"p -c "x # y\nz(\"q\")""#),
            ["p", "-c", "x # y\nz(\"q\")"]
        );
        assert_eq!(ok(r"'a\nb' 'c\'d'"), [r"a\nb", "c'd"]);
        assert_eq!(ok(r#"a\_b "c\_d" '' x"#), ["a", "b", "c d", "", "x"]);
        assert_eq!(ok("ls # rm -rf /"), ["ls"]);
        assert_eq!(ok("ls a#b"), ["ls", "a#b"]);
        assert_eq!(ok(r"ls \c rm"), ["ls"]);
        for bad in ["echo ${HOME}", "echo $X", r"a\ b", r#""a\c""#, "a\\", "'a"] {
            assert!(env_split_argv(bad).is_err(), "{bad:?}");
        }
        assert!(shell_expands(r#""a $b""#) && shell_expands("a`b`"));
        assert!(!shell_expands("'a $b'") && !shell_expands(r"a\$b"));
    }

    #[test]
    fn env_split_string_extraction() {
        assert!(env_split_string_payloads(&["FOO=1", "ls"], None).is_empty());
        assert!(env_split_string_payloads(&["-u", "S", "ls"], None).is_empty());
        assert!(
            env_split_string_payloads(&["-S", "\"rm", "-rf", "~/x\""], None)
                .iter()
                .any(|p| p == "rm -rf ~/x")
        );
        assert!(env_split_string_payloads(&["-iS'rm", "-rf", "~/x'"], None)
            .iter()
            .any(|p| p == "rm -rf ~/x"));
    }
}
