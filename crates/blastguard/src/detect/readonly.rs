use super::{
    exclude, first_shell_word, glob_literal_prefix, has_glob_meta, has_unresolvable_expansion,
    is_code_interpreter, is_exec_wrapper, is_shell, positional_operands, quote_aware_words,
    takes_shell_command_flag, Decision,
};
use crate::facts::readonly::ReadonlyFacts;

/// Commands that only READ their operands. Reading a gate's config
/// (`cat .claude/settings.json`, `grep hooks .githooks/pre-commit`) is routine
/// work and must stay Allow, so this set is what makes the unrecognised-verb
/// rule in [`unknown_verb_protected_ask`] affordable at all.
///
/// The list runs in the CLOSED direction, which is the whole reason it is
/// spelled this way round. A list of DESTRUCTIVE verbs rots open: every verb
/// nobody thought of (`unlink`, `ditto`, `ex`, `awk -i inplace`) is a free
/// bypass the day it is invented, which is exactly how finding 3 was produced.
/// A list of READ-ONLY verbs rots closed: a verb nobody thought of resolves to
/// Ask when it touches a protected path, which is what CLAUDE.md §3 asks of
/// "cannot determine". The residual cost is a false Ask on some unlisted
/// read-only tool aimed at a gate file — recoverable by a human, or by adding
/// the name here.
///
/// Shells, code interpreters and the shell-evaluation words (`eval`, `exec`,
/// `source`, `.`) are NOT listed here: they are exempted separately in
/// [`unknown_verb_protected_ask`] because they have dedicated analysis above
/// (payload re-analysis, the inline-eval-flag deny). RUNNING a hook script or
/// sourcing an rc file (`. ~/.bashrc`, `source .venv/bin/activate`) is not
/// modifying it, and what the payload then does is judged by the recursive
/// analysis, not by this rule.
const READ_ONLY_COMMANDS: &[&str] = &[
    // viewers / pagers
    "cat",
    "bat",
    "head",
    "tail",
    "less",
    "more",
    "nl",
    "od",
    "xxd",
    "hexdump",
    "strings",
    // search
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "ack", // listing / metadata
    "ls",
    "stat",
    "file",
    "du",
    "df",
    "wc",
    "realpath",
    "readlink",
    "dirname",
    "basename",
    "pwd",
    // comparison
    "diff",
    "cmp",
    "comm", // digests
    "md5",
    "md5sum",
    "sha1sum",
    "sha256sum",
    "sha512sum",
    "shasum",
    "cksum",
    // text transforms that write only to stdout.
    //
    // Round 4 (adversarial verifier): `sort` and `uniq` were HERE and are the
    // reason this list is not a set of "commands that only READ their operands"
    // — they both have OUTPUT-FILE forms (`sort -o FILE`, `uniq [IN [OUT]]`)
    // that TRUNCATE the named file (proven: each zeroed a real file). A command
    // that can write must not be silently exempted by a read-only rule, so they
    // are removed from this list and given dedicated arms (`analyze_sort`,
    // `analyze_uniq`) that Deny the output-onto-a-protected-path forms while
    // leaving pure reads Allow. The remaining entries write ONLY to stdout.
    "cut",
    "tr",
    "fold",
    "column",
    "paste",
    "join",
    "rev",
    // structured-data readers
    "jq",
    "yq", // shell builtins / navigation that create nothing destructive
    "echo",
    "printf",
    "true",
    "false",
    "test",
    // `[` is `test` under another name, and `[[` is bash's conditional
    // expression: both only evaluate a condition over their operands (a
    // command substitution inside one is judged on its own). Before the
    // compound-syntax fix (1875f626) they were reached as the "unknown verb"
    // of `if [ -f .githooks/pre-commit ]; then …`.
    "[",
    "[[",
    "which",
    "type",
    "whereis",
    "cd",
    "pushd",
    "popd",
    "mkdir",
    "export",
    "set",
    "unset",
];

fn is_read_only_command(cmd: &str) -> bool {
    READ_ONLY_COMMANDS.contains(&cmd)
}

/// `rg --pre CMD` / `rg --pre=CMD` runs `CMD FILE` for every searched file, so
/// an `rg` carrying it is NOT data-only even though plain `rg` is read-only
/// (1f037eb5). Matched on the exact flag token (`--pre-glob` only selects which
/// files get preprocessed and executes nothing). Any `--pre` token counts,
/// including one after `--`: over-asking is the restrictive side. The value of
/// `--pre-glob` is deliberately NOT skipped as a flag value below: that skip
/// applied to every head and let `gzip -- --pre-glob <protected>` through;
/// leaving it an operand only over-asks for `rg` (the restrictive side).
///
/// `ag --pager CMD` / `ack --pager=CMD` is the same hazard (e33849bd): the
/// pager is a caller-chosen program that is fed the matched lines (protected
/// file content), so `--pager sh` runs it. The option name (the part before
/// `=`) counts when it is `--pager` or an unambiguous long-option abbreviation
/// of it at least `--pag` long (getopt_long / Getopt::Long accept `--pag`,
/// `--page`). `--pager-glob`, `--pagerx`, `--nopager` and `--no-pager` are NOT
/// matched. As for `rg`, any such token counts even after `--`, and no
/// flag-value skip is added.
fn has_exec_flag(cmd: &str, rest: &[&str]) -> bool {
    let any_word = |f: &dyn Fn(&str) -> bool| {
        rest.iter().any(|t| {
            let w = first_shell_word(t).unwrap_or_else(|| (*t).to_string());
            f(&w)
        })
    };
    match cmd {
        "rg" => any_word(&|w| w == "--pre" || w.starts_with("--pre=")),
        "ag" | "ack" => any_word(&|w| {
            let name = w.split('=').next().unwrap_or(w);
            name.len() >= 5 && "--pager".starts_with(name)
        }),
        _ => false,
    }
}

/// `ACK_PAGER=CMD ack …` / `ACK_PAGER_COLOR=CMD ack …` (ba09708a): ack
/// documents both variables as "a pager program ... to which ack will send its
/// output" and `--pager` as "This can also be specified via the ACK_PAGER and
/// ACK_PAGER_COLOR environment variables" — the same caller-chosen program fed
/// the matched lines that [`has_exec_flag`] refuses for `--pager` (e33849bd).
///
/// `prefix` is the segment's words before the command word. Any of them whose
/// name part (before `=`, a trailing `+` of `NAME+=` dropped, one level of
/// quoting removed) is one of the two variables counts, whatever the value,
/// EXCEPT a plain EMPTY `ACK_PAGER=` (names no pager, dd9d3e31): `ACK_PAGER=less`
/// and an unresolvable `ACK_PAGER="$X"` lose the exemption, as every
/// `--pager=…` value does. A quoted prefix word
/// (`'ACK_PAGER=sh' ack`) is a command name to bash, not an assignment;
/// matching it anyway only over-asks (the restrictive side).
///
/// This function sees only the ack segment's own prefix. An EARLIER segment of
/// the same command line that sets the variable (`export ACK_PAGER=sh; ack …`,
/// `declare -x ACK_PAGER=sh; ack …`) is judged by [`line_sets_ack_pager_before`]
/// (a700901f) instead. NOT covered by either (the variable reaches ack from
/// outside the command line, or through a word neither parses as an
/// assignment): an inherited environment, `ACKRC` / `.ackrc` carrying
/// `--pager`, `eval 'export ACK_PAGER=sh'`, `read ACK_PAGER`, `printf -v
/// ACK_PAGER …`. `ag` reads no pager variable (its only `getenv` calls are
/// `TERM`, `HOME` and `XDG_CONFIG_HOME`), so only `ack` is keyed here.
fn env_selects_pager(cmd: &str, prefix: &[&str]) -> bool {
    cmd == "ack"
        && prefix
            .iter()
            .any(|t| names_ack_pager(t, false) && !is_empty_value_exempt_assignment(t))
}

/// DATA: variables whose plain assignment with an EMPTY value (`NAME=`) names
/// no program and is therefore exempt (dd9d3e31, df96786a). Only the plain
/// `NAME=` form with exactly this name qualifies: `ACK_PAGER+=` and
/// `ACK_PAGER_COLOR=` are deliberately absent (restrictive side). A new
/// exemption is a new row here, not a new function.
const EMPTY_VALUE_EXEMPT_ENV_VARS: &[&str] = &["ACK_PAGER"];

/// Generic lookup over [`EMPTY_VALUE_EXEMPT_ENV_VARS`]: true when `raw` (after
/// one level of quoting removal) is `NAME=<value>` with `NAME` a table row and
/// the value empty (whitespace-only counts as empty), mirroring
/// `env_exec_var_verdict`.
fn is_empty_value_exempt_assignment(raw: &str) -> bool {
    let w = first_shell_word(raw).unwrap_or_else(|| raw.to_string());
    w.split_once('=')
        .is_some_and(|(name, v)| EMPTY_VALUE_EXEMPT_ENV_VARS.contains(&name) && v.trim().is_empty())
}

/// True when the shell word `raw` (one level of quoting removed) is an
/// assignment `NAME=…` / `NAME+=…` to `ACK_PAGER` or `ACK_PAGER_COLOR`, or,
/// when `bare_ok`, the bare name itself (`export ACK_PAGER`). The value is
/// never inspected.
fn names_ack_pager(raw: &str, bare_ok: bool) -> bool {
    let w = first_shell_word(raw).unwrap_or_else(|| raw.to_string());
    let name = match w.split_once('=') {
        Some((name, _)) => name.strip_suffix('+').unwrap_or(name),
        None if bare_ok => w.as_str(),
        None => return false,
    };
    matches!(name, "ACK_PAGER" | "ACK_PAGER_COLOR")
}

/// True when `word` (unquoted) is a shell assignment word `NAME=…` /
/// `NAME+=…` with a valid identifier `NAME` — the words bash takes as
/// assignments at the head of a simple command.
fn is_assignment_word(raw: &str) -> bool {
    let w = first_shell_word(raw).unwrap_or_else(|| raw.to_string());
    w.split_once('=').is_some_and(|(name, _)| {
        let name = name.strip_suffix('+').unwrap_or(name);
        let mut cs = name.chars();
        cs.next()
            .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
            && cs.all(|c| c == '_' || c.is_ascii_alphanumeric())
    })
}

/// True when a segment STRICTLY BEFORE `seg_idx` of `line` sets `ACK_PAGER` /
/// `ACK_PAGER_COLOR` by a SHELL ASSIGNMENT (a700901f). Only two word positions
/// count, so a word that merely contains the text (`grep ACK_PAGER= README`,
/// `printf ACK_PAGER=x`) does not:
///
/// * the segment's leading assignment words, before its command word
///   (`ACK_PAGER=sh;` updates an inherited exported variable). This also
///   counts a prefix on another command (`ACK_PAGER=sh other_cmd; ack …`),
///   which bash does NOT persist — counted anyway, on the restrictive side;
/// * the operands of a declaration builtin `export` / `declare` / `typeset` /
///   `readonly` / `local` (optionally behind `builtin` / `command`), where a
///   bare name also counts (`export ACK_PAGER`, `declare -x ACK_PAGER`), and
///   options are skipped (`export -- ACK_PAGER=sh`, `export X=1
///   ACK_PAGER=sh`). Without `-x` a declaration still updates an inherited
///   exported variable, so the option is not required.
///
/// The value is ignored, as in [`env_selects_pager`]: an undeterminable
/// `export ACK_PAGER="$X"` counts. Leading `(` / `{` and the reserved words
/// `!`, `then`, `do`, `else`, `time`, … are skipped before the command word.
/// When `seg_idx` is past the end of the line's segments the earlier text
/// cannot be located, which resolves to the restrictive `true`.
pub(super) fn line_sets_ack_pager_before(line: &str, seg_idx: usize) -> bool {
    let segs = super::split_segments(line);
    if seg_idx > segs.len() {
        return true;
    }
    segs.iter().take(seg_idx).any(|seg| {
        let seg = seg.trim_start_matches(|c: char| c == '(' || c == '{' || c.is_whitespace());
        let words = quote_aware_words(seg);
        let mut it = words.iter().map(String::as_str).peekable();
        const SKIP: &[&str] = &[
            "!", "{", "(", "if", "then", "elif", "else", "while", "until", "do", "time",
        ];
        while it.next_if(|w| SKIP.contains(w)).is_some() {}
        while let Some(w) = it.next_if(|w| is_assignment_word(w)) {
            if names_ack_pager(w, false) {
                return true;
            }
        }
        let wrapper = |w: &&str| matches!(*w, "builtin" | "command");
        while it.next_if(wrapper).is_some() {}
        let declares = it.next().is_some_and(|head| {
            let head = first_shell_word(head).unwrap_or_else(|| head.to_string());
            matches!(
                head.as_str(),
                "export" | "declare" | "typeset" | "readonly" | "local"
            )
        });
        declares && it.any(|w| !w.starts_with('-') && names_ack_pager(w, true))
    })
}

/// a700901f: the verdict for `ack` at `tokens[idx]` when an earlier segment of
/// `line` sets its pager variable ([`line_sets_ack_pager_before`]) — the
/// variable reaches ack exactly as an assignment prefix does, so it is judged
/// as one (facts with `pager_env`, rules in `rules/readonly.toml`). `None` for
/// any other command word or when no earlier segment sets it.
pub(super) fn ack_exported_ask(
    tokens: &[&str],
    idx: usize,
    line: &str,
    seg_idx: usize,
) -> Option<Decision> {
    if super::normalized_command(tokens[idx]) != "ack" || !line_sets_ack_pager_before(line, seg_idx)
    {
        // No earlier segment selected a pager: nothing for this rule to add (the
        // ordinary judgment of the command word runs from `analyze_command_at`).
        return None;
    }
    // An earlier segment of the line sets the pager variable: judge as if this
    // `ack` carried that assignment itself.
    let facts = gather("ack", &[], &tokens[idx + 1..], true);
    Some(crate::ruleengine::judge_readonly(&facts))
}

/// True when `cmd` is a read-only command whose words after the head are DATA
/// (a pattern, paths, text), never a command line the program runs. The
/// unknown-head tail rule (`unknown_wrapper_ask`) must not re-read them: with
/// `grep -rn truncate <glob>` the pattern word `truncate` was taken for the
/// start of a `truncate` command line and the whole command was refused.
///
/// This is an explicit ALLOWLIST, not "READ_ONLY_COMMANDS minus a denylist":
/// only heads that cannot execute any argument under any option qualify
/// (`grep`/`egrep`/`fgrep`, `cat`, `head`, `tail`, `wc`, `ls`, `stat`, `du`).
/// Every other read-only head keeps the tail rule because some option can run
/// its argument: `bat --pager <cmd>`, `less`/`more` (`+cmd`, LESSOPEN),
/// `rg --pre <prog>`, `ag`/`ack --pager`. So `bat --pager rm -rf /etc` and
/// `rg --pre rm …` still ask, and `ag`/`ack` carrying a `--pager` option (or an
/// abbreviation of it) are not read-only-exempt for a protected operand
/// ([`has_exec_flag`], e33849bd).
pub(super) fn argv_is_data_only(cmd: &str) -> bool {
    is_read_only_command(cmd)
        && matches!(
            cmd,
            "grep" | "egrep" | "fgrep" | "cat" | "head" | "tail" | "wc" | "ls" | "stat" | "du"
        )
}

/// Options of the lookup heads (`man` / `whatis` / `apropos`) that are known not
/// to run a program. An ALLOWLIST: `man -P CMD` / `--pager` / `-H` / `-B`
/// (browser) run a caller-chosen command, and any other option may too, so a
/// lookup head carrying an option outside this list keeps the unknown-head tail
/// rule (the restrictive side).
const LOOKUP_SAFE_OPTIONS: &[&str] = &[
    "-a",
    "-f",
    "-k",
    "-w",
    "-W",
    "-s",
    "-S",
    "-l",
    "-r",
    "-e",
    "--all",
    "--whatis",
    "--apropos",
    "--where",
    "--path",
    "--help",
    "--usage",
    "-V",
    "--version",
];

/// What the pager / browser options of a lookup head (`man` / `whatis` /
/// `apropos`) name (419bd9f2). `-P CMD` / `-PCMD` / `--pager CMD` / `--pager=CMD`
/// (and unambiguous abbreviations `--pag`..) name a program that is fed the page
/// on stdin; `-H` / `-B` / `--html[=B]` run a browser that no argument pins down.
pub(super) enum LookupPager {
    /// No such option: the allowlist ([`operands_are_data`]) decides.
    None,
    /// Program words (each judged by the caller as a command head).
    Programs(Vec<String>),
    /// A program is run but its identity is not on the command line (browser
    /// options, a pager option without a value, an empty value): restrictive side.
    Undetermined,
}

/// The unquoted shell word that starts at byte `off` of token `j`, and how many
/// whitespace tokens it spans (`'rm -rf /'` is one word over three tokens).
/// `None` when the word is not determinable (past the end, an open quote).
fn word_value(args: &[&str], j: usize, off: usize) -> Option<(String, usize)> {
    if j >= args.len() {
        return None;
    }
    let span = super::payload::shell_word_token_span(args, j)?;
    let text = args[j..j + span].join(" ");
    let v = first_shell_word(text.get(off..)?)?;
    Some((v, span))
}

/// STATED EXCEPTION to rules-as-data: the engine has no fact for "value of a
/// `man` option", so the option table (`-P`, `--pager`, `-H`, `-B`, `--html`) is
/// code here. Everything beyond extraction (judging the program) is delegated to
/// the ordinary command judgement by the caller.
pub(super) fn lookup_pager_options(args: &[&str]) -> LookupPager {
    let mut progs: Vec<String> = Vec::new();
    let mut undetermined = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        if a == "--" {
            break;
        }
        if let Some(long) = a.strip_prefix("--") {
            let (name, val) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            if name.len() >= 3 && "pager".starts_with(name) {
                let (j, off) = match val {
                    Some(v) => (i, a.len() - v.len()),
                    None => (i + 1, 0),
                };
                match word_value(args, j, off) {
                    Some((v, span)) if !v.is_empty() => {
                        progs.push(v);
                        i = j + span - 1;
                    }
                    _ => undetermined = true,
                }
            } else if name.len() >= 2 && "html".starts_with(name) {
                undetermined = true;
            }
        } else if a.starts_with('-') && a.len() > 1 {
            let body = &a[1..];
            for (k, c) in body.char_indices() {
                if c == 'P' {
                    let (j, off) = if k + 1 < body.len() {
                        (i, 1 + k + 1)
                    } else {
                        (i + 1, 0)
                    };
                    match word_value(args, j, off) {
                        Some((v, span)) if !v.is_empty() => {
                            progs.push(v);
                            i = j + span - 1;
                        }
                        _ => undetermined = true,
                    }
                    break;
                }
                if c == 'H' || c == 'B' {
                    undetermined = true;
                    break;
                }
            }
        }
        i += 1;
    }
    if undetermined {
        LookupPager::Undetermined
    } else if progs.is_empty() {
        LookupPager::None
    } else {
        LookupPager::Programs(progs)
    }
}

/// Verdict (419bd9f2) for a lookup head whose pager / browser option runs a
/// program, `None` when it has none that is not Allow (the caller then applies
/// [`operands_are_data`]). The program is judged as the shell would run it, with
/// the page on stdin: `cat manpage | PROG` (the page text is not a literal the
/// gate can read, so `printf x | PROG` would be wrongly Allow). `MANPAGER=` /
/// `PAGER=` prefixes (`before`) name the same program. A program the command
/// line does not name resolves to Ask.
pub(super) fn lookup_pager_verdict(
    head_name: &str,
    head_tok: &str,
    before: &[&str],
    args: &[&str],
    judge_line: &mut dyn FnMut(&str) -> Decision,
) -> Option<Decision> {
    if !matches!(head_name, "man" | "whatis" | "apropos") {
        return None;
    }
    // `MANOPT=` carries man options (read before the argv ones); `MANPAGER=` /
    // `PAGER=` name the pager. Values are unquoted shell words (a quoted value
    // spans several whitespace tokens).
    let mut env_pagers: Vec<String> = Vec::new();
    let mut manopt: Vec<String> = Vec::new();
    let mut undetermined = false;
    let mut i = 0;
    while i < before.len() {
        let t = before[i];
        let hit = ["MANPAGER=", "PAGER=", "MANOPT="]
            .into_iter()
            .find(|n| t.starts_with(n));
        if let Some(name) = hit {
            match word_value(before, i, name.len()) {
                Some((v, span)) => {
                    if name == "MANOPT=" {
                        manopt.extend(v.split_whitespace().map(str::to_string));
                    } else if v.is_empty() {
                        undetermined = true;
                    } else {
                        env_pagers.push(v);
                    }
                    i += span;
                    continue;
                }
                None => undetermined = true,
            }
        }
        i += 1;
    }
    let opt_words: Vec<&str> = manopt
        .iter()
        .map(String::as_str)
        .chain(args.iter().copied())
        .collect();
    let mut pager = lookup_pager_options(&opt_words);
    if undetermined {
        pager = LookupPager::Undetermined;
    } else if !env_pagers.is_empty() {
        pager = match pager {
            LookupPager::Undetermined => LookupPager::Undetermined,
            LookupPager::Programs(mut p) => {
                p.extend(env_pagers);
                LookupPager::Programs(p)
            }
            LookupPager::None => LookupPager::Programs(env_pagers),
        };
    }
    match pager {
        LookupPager::None => None,
        LookupPager::Undetermined => {
            let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                crate::facts::analysis_limit::class::UNKNOWN_HEAD_UNKNOWN_TAIL,
            );
            facts.head = head_tok.to_string();
            facts.detail =
                "its pager / browser option runs a program that the command line does not name"
                    .to_string();
            Some(super::analysis_call::judge(&facts))
        }
        LookupPager::Programs(progs) => {
            let mut v = Decision::Allow;
            for p in progs {
                // The value is a shell command line (man-db runs the pager
                // through a shell): judge each statement with the page as stdin.
                for seg in super::segment::split_segments(&p) {
                    v = super::stronger(v, judge_line(&format!("cat manpage | {seg}")));
                }
            }
            if matches!(v, Decision::Allow) {
                None
            } else {
                Some(v)
            }
        }
    }
}

/// True when the operands of `cmd` (with its arguments `args`) are data that no
/// option can turn into a command to run, so the unknown-head tail rule must not
/// re-read them: [`argv_is_data_only`] heads, plus (1f502d8c) `echo` / `printf`,
/// which print their operands, and the lookup heads `man` / `whatis` / `apropos`,
/// which look them up — the latter only when every option is in
/// [`LOOKUP_SAFE_OPTIONS`]. No word of the operands matters (no power-word case).
pub(super) fn operands_are_data(cmd: &str, args: &[&str]) -> bool {
    if argv_is_data_only(cmd) {
        return true;
    }
    match cmd {
        "echo" | "printf" => true,
        // User ruling 2026-12-05: `adb` is a different command word from the host
        // `reboot` family; `adb reboot` reboots the device, so its operands are
        // data to the host-side rules.
        "adb" => true,
        "man" | "whatis" | "apropos" => args
            .iter()
            .filter(|a| a.starts_with('-') && a.len() > 1)
            .all(|a| LOOKUP_SAFE_OPTIONS.contains(a)),
        _ => false,
    }
}

/// Rules as data: options of a KNOWN plugin program whose separate-form VALUE
/// is a free-text label the program stores in its own state (never opens, writes
/// or deletes as a path). Such a value is not a path operand, so it is skipped
/// by the unknown-verb protected-path check (6ae96c45: `overwatch begin --scope
/// "crates/blastguard"` is a lease label, not a write to that tree). Keyed on
/// the program NAME, like the `backlog` exemption: a different program
/// installed under the same name inherits it. List ONLY options that really
/// take a stored label; an option that names a file must never be added.
const LABEL_VALUE_FLAGS: &[(&str, &[&str])] = &[(
    "overwatch",
    &["--key", "--title", "--scope", "--done-criteria", "--note"],
)];

/// The [`LABEL_VALUE_FLAGS`] row for `cmd` (empty when it has none).
fn label_value_flags(cmd: &str) -> &'static [&'static str] {
    LABEL_VALUE_FLAGS
        .iter()
        .find(|(name, _)| *name == cmd)
        .map_or(&[], |(_, flags)| flags)
}

/// Verdict for a command this module has NO rule for, when one of its operands
/// names (or contains) a protected gate/hook/policy path.
///
/// Round 2 (adversarial verifier). The catch-all arm of the dispatch was
/// `other => Allow` (modulo `mkfs`), so every verb without an arm reached every
/// protected path unclassified — measured ALLOW on 0.2.19: `unlink <protected>`,
/// `rmdir .githooks`, `patch -p1 <protected>`, `ed`/`ex` scripts, `awk -i
/// inplace`, `gzip`/`bzip2`/`xz` (which REPLACE their input), `rsync -a --delete
/// … .claude/hooks/`, `ditto`, `tar -x -C .claude`, `unzip -d`.
///
/// The choice made here, stated explicitly because the alternative was on the
/// table: this is a GENERAL PRINCIPLE with a read-only exemption, not a list of
/// destructive verbs. An unknown verb pointed at a protected path is the literal
/// definition of "cannot determine" — blastguard does not know whether it reads,
/// rewrites or deletes — and CLAUDE.md §3 says that resolves to the restrictive
/// side. `Ask` rather than `Deny` because the honest content of the verdict is a
/// refusal to guess, not a claim about the command (`model.rs`: "it is NOT a
/// verdict about the command, it is a refusal to guess about one"); with no
/// human present the hardening step collapses it to Deny anyway, so the
/// restrictive resolution holds either way.
///
/// MIGRATED (readonly-migrate): this function no longer decides anything. It
/// extracts the facts ([`gather`]) and the verdict comes from the declarative
/// rules in `rules/readonly.toml` through the rule engine
/// (`ruleengine::judge_readonly`). The prose above is the rationale those rules
/// encode.
///
/// A verb-list version of this rule was rejected on the evidence: the list in
/// the finding above IS the list somebody would have written in round 1, and it
/// was assembled by an adversary probing round 1's gaps, not by foresight.
///
/// OPERANDS ARE SHELL WORDS, NOT WHITESPACE FRAGMENTS (1875f626). `rest` comes
/// from the segment tokeniser, which splits on whitespace only, so a quoted
/// argument arrived here in pieces: `backlog add "harden .githooks/pre-commit"`
/// yielded the "operand" `.githooks/pre-commit"` (quote attached), and a
/// quoted multi-line `--notes "…\n.githooks/pre-commit …"` yielded the bare
/// line fragment as if it were a path argument. Both are FREE TEXT inside one
/// argument, not a path the program was handed. Whether a fragment matched was
/// an accident of glob shape: `.githooks/pre-commit"` matched (`.githooks/**`
/// takes anything below it, stray quote included) while the fragment
/// `.claude/settings.json"` of `"see .claude/settings.json"` matched nothing
/// (measured on 0.2.78: the first asked, the second was allowed). So the
/// operands are re-read here as whole shell words ([`quote_aware_words`]) with
/// one level of quoting removed ([`first_shell_word`]) before the path test.
///
/// A command word that is itself an unexpanded expansion (`$B …`) is not an
/// unknown VERB — it is an unknown PROGRAM, the refusal
/// `unresolvable-command-word` already names (`unknown_wrapper_ask`). It still
/// asks here (the program could be anything, including a writer), worded as
/// that refusal so the two classes stay separable in `rule_id`.
pub(super) fn unknown_verb_protected_ask(cmd: &str, rest: &[&str]) -> Decision {
    unknown_verb_protected_ask_after(cmd, &[], rest)
}

/// [`unknown_verb_protected_ask`] for a command word that stands behind the
/// words `prefix` (the segment's tokens before it: leading `NAME=value`
/// assignments and any wrapper words). An `ack` whose environment selects a
/// pager through such an assignment loses the read-only exemption exactly as
/// `ack --pager` does ([`env_selects_pager`], ba09708a).
pub(super) fn unknown_verb_protected_ask_after(
    cmd: &str,
    prefix: &[&str],
    rest: &[&str],
) -> Decision {
    let facts = gather(cmd, prefix, rest, false);
    crate::ruleengine::judge_readonly(&facts)
}

/// Extract the readonly-family facts for the command word `cmd` standing behind
/// the words `prefix` with operands `rest`. `earlier_pager` is true when an
/// EARLIER segment of the line sets the ack pager variable
/// ([`line_sets_ack_pager_before`]). Facts only: what to do with them is
/// decided by `rules/readonly.toml`.
pub(super) fn gather(
    cmd: &str,
    prefix: &[&str],
    rest: &[&str],
    earlier_pager: bool,
) -> ReadonlyFacts {
    let words = quote_aware_words(&rest.join(" "));
    let raw: Vec<&str> = words.iter().map(String::as_str).collect();
    let protected_operand = positional_operands(&raw, label_value_flags(cmd))
        .into_iter()
        .map(|raw_op| first_shell_word(raw_op).unwrap_or_else(|| raw_op.to_string()))
        .find(|op| {
            if has_glob_meta(op) {
                glob_literal_prefix(op)
                    .map(|p| exclude::touches_protected(&p))
                    .unwrap_or(false)
            } else {
                exclude::touches_protected(op)
            }
        });
    ReadonlyFacts {
        cmd: cmd.to_string(),
        read_only: is_read_only_command(cmd),
        exec_flag: has_exec_flag(cmd, rest),
        pager_env: earlier_pager || env_selects_pager(cmd, prefix),
        exempt_head: is_shell(cmd)
            || is_code_interpreter(cmd)
            || matches!(cmd, "eval" | "exec" | "source" | "."),
        backlog_safe: cmd == "backlog" && !backlog_writes_operand_paths(rest),
        protected_operand,
        head_expansion: has_unresolvable_expansion(cmd),
    }
}

/// Index of the command word in a tokenised segment: past leading `NAME=value`
/// assignments and an `env NAME=value ...` prefix. `None` when the segment has
/// no command word (empty, or assignments only).
fn command_head_index(words: &[String]) -> Option<usize> {
    let mut head_at = words
        .iter()
        .position(|w| !is_assignment_word(w))
        .unwrap_or(words.len());
    // `env NAME=value ... CMD`: the assignments reach CMD exactly as a prefix does.
    if words
        .get(head_at)
        .map(|w| super::normalized_command(w))
        .as_deref()
        == Some("env")
    {
        head_at += 1;
        while words.get(head_at).is_some_and(|w| is_assignment_word(w)) {
            head_at += 1;
        }
    }
    (head_at < words.len()).then_some(head_at)
}

/// True when a readonly `Covered(Allow)` derived from this line's facts must NOT
/// stand as the verdict on the whole line: the line has more than one command
/// word (list segments, or the stages of a pipeline) and at least one of them is
/// NOT a plain read-only verb, or the line cannot be split with certainty.
///
/// User rulings 2026-12-02 (spec §8.1): the segments are the `;` / newline / `&&`
/// / `||` / `&` pieces ([`super::list_split::split_list`]; a pipeline is ONE
/// segment); a readonly Allow on a pipeline needs EVERY stage's head to be
/// read-only (`ls | wc -l` keeps it, `cat x | sudo -n true` does not). Restrictive
/// on doubt: an `Undetermined` split, or a stage whose command word cannot be
/// determined (assignments only, ...), counts as not read-only. A line with fewer
/// than two command words returns false (nothing else to cover).
pub(crate) fn is_compound_with_non_readonly_segment(command: &str) -> bool {
    let harness_core::verdict::Determination::Known(list) = super::list_split::split_list(command)
    else {
        return true;
    };
    let words: Vec<Vec<String>> = list
        .iter()
        .flat_map(|seg| super::split_segments(seg))
        .map(|stage| quote_aware_words(&stage))
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() < 2 {
        return false;
    }
    words.iter().any(|w| {
        command_head_index(w)
            .map(|i| !is_read_only_command(&super::normalized_command(&w[i])))
            .unwrap_or(true)
    })
}

/// Facts for the top-level command string (shadow composition only): the first
/// segment whose command word is a plain read-only verb, preferring the one
/// that touches a protected operand (most strongly behind an exec flag or pager
/// variable), else `None` when there is no such segment. Segments
/// behind a wrapper / shell string are out of scope here: their command word is
/// not a read-only verb, and the detector evaluates them at its own judgment
/// point after unwrapping.
///
/// The facts describe ONE segment only. On a compound line they are therefore
/// not a verdict on the whole line: `shadow::compose_detect_with_tee` discards a
/// resulting `Covered(Allow)` unless every segment is read-only
/// ([`is_compound_with_non_readonly_segment`]; spec §8.1, ruling 2026-12-02).
pub(crate) fn top_level_facts(command: &str) -> Option<ReadonlyFacts> {
    let mut chosen: Option<ReadonlyFacts> = None;
    for (i, seg) in super::split_segments(command).iter().enumerate() {
        let words = quote_aware_words(seg);
        let Some(head_at) = command_head_index(&words) else {
            continue;
        };
        let head = super::normalized_command(&words[head_at]);
        if !is_read_only_command(&head) {
            continue;
        }
        let prefix: Vec<&str> = words[..head_at].iter().map(String::as_str).collect();
        let rest: Vec<&str> = words[head_at + 1..].iter().map(String::as_str).collect();
        let earlier = head == "ack" && line_sets_ack_pager_before(command, i);
        let f = gather(&head, &prefix, &rest, earlier);
        // Prefer the segment with the strongest reason to look: a protected operand
        // behind an exec flag / pager variable, then any protected operand.
        let score = |f: &ReadonlyFacts| match (&f.protected_operand, f.exec_flag || f.pager_env) {
            (Some(_), true) => 2,
            (Some(_), false) => 1,
            (None, _) => 0,
        };
        if chosen.as_ref().is_none_or(|c| score(&f) > score(c)) {
            chosen = Some(f);
        }
    }
    chosen
}

/// True when a `backlog` invocation may WRITE to a path it was handed as an
/// operand.
///
/// `backlog` is this repository's task-queue CLI (`crates/backlog/src/main.rs`,
/// clap `Command` enum). Its positional operands and flag values are task
/// TEXT and ids (`add --title … --notes …`, `done <id>`, `edit <id>`), plus a
/// `--project` path that only LOCATES the store (the write goes to the store
/// file under that project's root, never to the path given). Free text that
/// mentions `.githooks/pre-commit` is a note about the gate, not an operation
/// on it, and asking about it was pure friction (1875f626: 14 recurrences).
///
/// The one exception is `merge-driver BASE OURS THEIRS`, which writes the
/// merged result INTO `OURS` — a real file operand — so any invocation that
/// contains that subcommand word keeps the generic unknown-verb rule. Matching
/// the word ANYWHERE (not only in first position) is deliberate: it keeps the
/// exception if a global option is ever added in front of the subcommand, at
/// the cost of a rare ask for free text consisting of exactly that word.
///
/// Scope, stated so a reviewer can check it rather than trust it: this is
/// keyed on the program NAME. A different program installed as `backlog`
/// would inherit it. Every other subcommand either writes only the store,
/// writes a fixed file it does not take as an operand (`install` /
/// `uninstall` edit `~/.claude/settings.json` — not an operand, so this rule
/// never saw it before either), or is rejected by clap without side effects
/// (an unknown subcommand such as `show`). If a new subcommand that writes an
/// operand path is added to `backlog`, it must be added here.
fn backlog_writes_operand_paths(rest: &[&str]) -> bool {
    rest.iter()
        .any(|t| first_shell_word(t).as_deref() == Some("merge-driver"))
}

/// True when `cmd` is a command word this module has an actual opinion about —
/// either a rule arm in `analyze_command_at`, a re-analysis arm, or a wrapper
/// whose payload is already followed.
///
/// Kept in lockstep with `analyze_command_at`'s `match` and the arms above it;
/// `unknown_wrapper_ask_covers_every_unrecognized_head` pins that a head this
/// returns false for really does fall through to the catch-all Allow arm.
pub(super) fn is_recognized_command(cmd: &str) -> bool {
    // Rule arms in `analyze_command_at`'s match (the `mkfs` arm is a prefix).
    matches!(
        cmd,
        "rm" | "git"
            | "find"
            | "xargs"
            | "parallel"
            | "sem"
            | "truncate"
            | "shred"
            | "dd"
            | "chmod"
            | "chown"
            | "tee"
            | "eval"
            | "exec"
            | "source"
            | "."
            | "-exec"
            | "-execdir"
            | "-ok"
            | "-okdir"
            | "curl"
            | "wget"
            | "nc"
            | "ncat"
            | "netcat"
    ) || cmd.starts_with("mkfs")
        // Re-analysis / wrapper arms.
        || is_shell(cmd)
        || is_code_interpreter(cmd)
        || is_exec_wrapper(cmd)
        || takes_shell_command_flag(cmd)
}
