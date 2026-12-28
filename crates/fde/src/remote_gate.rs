//! PreToolUse gate rule for `fde remote-apply`: the local effect of a signed
//! remote answer (ratification, push grant, forget, handover). Only `backlog
//! ask apply-signed` may run it, as a subprocess the gate never sees; run from
//! a Bash tool call it would write those records without a human answer.
//! Same shapes as `ask-record` / `push-grant`: the word check, and the text
//! check unless the command only prints text (a grep mention stays allowed).

use harness_core::verdict::Verdict;

use std::path::Path;

use crate::gate::{guard_area, invokes_fde_verb, only_prints_text, word_invokes_fde_verb, Checked};

const VERB: &str = "remote-apply";

/// `Some(violation)` when the Bash `command` invokes `fde remote-apply`.
fn remote_apply_verdict(command: &str) -> Option<Verdict> {
    if word_invokes_fde_verb(command, VERB)
        || (invokes_fde_verb(command, VERB) && !only_prints_text(command))
    {
        return Some(Verdict::violation(
            "the Bash command names `fde remote-apply`, the local effect of a signed remote \
             answer; only `backlog ask apply-signed` may run it (run from Bash it would write \
             ratification / push-grant / forget / handover records without a human answer)",
        ));
    }
    None
}

const HUMAN_ONLY: &str = "remote trust is human-only: the model may not enroll or revoke \
    keys. The trust store (`trusted-keys`, `revoked-keys`) is in the root-owned \
    `/etc/harness/remote` (macOS: `/private/etc/harness/remote`); the human changes it by \
    running `sudo backlog remote enroll ...` or `sudo backlog remote revoke ...` in their own \
    terminal. This gate also refuses model writes (Bash writes and Write/Edit) under the \
    account home's `~/.harness`, including the per-user state in `~/.harness/remote` (nonces, \
    machine-key). Plain reads are not refused (a glob that may reach `~/.harness` is refused \
    even in a read)";

/// `backlog [opts] remote enroll|revoke` anywhere in `command` (text check on
/// delimiter-split tokens: wrappers, env prefixes, absolute paths, `sh -c`,
/// `&&` all reduce to the same tokens). Over-broad on purpose (denies).
fn invokes_trust_change(command: &str) -> bool {
    let toks: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || "<>|;&()'\"`".contains(c))
        .filter(|t| !t.is_empty())
        .collect();
    let Some(first) = toks
        .iter()
        .position(|t| t.rsplit('/').next() == Some("backlog") || t.contains('$'))
    else {
        return false;
    };
    toks[first + 1..]
        .windows(2)
        .any(|w| w[0] == "remote" && (w[1] == "enroll" || w[1] == "revoke"))
}

/// The Bash-command rules of this module: `fde remote-apply`, and
/// `backlog remote enroll|revoke` (not when the command only prints text).
pub(crate) fn bash_verdict(command: &str) -> Option<Verdict> {
    if invokes_trust_change(command) && !only_prints_text(command) {
        return Some(Verdict::violation(HUMAN_ONLY));
    }
    remote_apply_verdict(command)
}

/// The human-only areas of `gate::state_dir_guard`: `<fde_home>/push-human.toml`
/// (generic state-dir verdict) and `<account home>/.harness` AS A WHOLE, through
/// the same `guard_area` machinery as `~/.fde` (removal, rename, symlink
/// replacement, cp/rsync into it, cd-relative writes, globs, Write/Edit on
/// anything under it). That area includes `.harness/remote`, the per-user remote
/// state (`nonces`, `machine-key`, ...). It is not the trust store: that one is
/// the root-owned `/etc/harness/remote` (`harness_core::remote_sig::remote_dir`),
/// which this rule does not cover. `home` is the account home the gate already
/// resolved, so an unset `$HOME` denies nothing unrelated.
pub(crate) fn human_only_files(checked: &Checked, fde_home: &Path, home: &Path) -> Option<Verdict> {
    if let Some(v) = guard_area(checked, &fde_home.join("push-human.toml")) {
        return Some(v);
    }
    let area = home.join(".harness");
    if let Checked::Bash { command, .. } = checked {
        if glob_reaches(command, &area, home) {
            return Some(Verdict::violation(HUMAN_ONLY));
        }
    }
    guard_area(checked, &area).map(|_| Verdict::violation(HUMAN_ONLY))
}

/// A glob word whose literal prefix (after `~` / `$HOME` expansion to the
/// account home) is inside `area` or a prefix of it: it may name something in
/// the area even when it matches nothing today, so it is denied. Relative
/// globs are judged by the cwd / `cd` checks of `guard_area`.
///
/// Which words are glob candidates depends on the command. The precise path
/// ([`quoted_glob_words`]) is taken only when both hold:
/// (i) the command has no `$`, backtick or `#` anywhere, every `"` closes and
/// holds no backslash (a double-quoted word is then literal, like a single-quoted
/// one), no `<` `>` `(`
/// `)` `{` `}` outside single quotes, and no `&` outside single quotes other
/// than as part of `&&`;
/// (ii) every simple command (split at `;` `&&` `||` `|` and newline outside
/// single quotes) is in the fixed table of [`in_read_table`].
/// On that path only words with a `*` `?` `[` outside single quotes (and not
/// backslash-escaped) are globs. Any other command is judged as before: it is
/// split at whitespace and shell punctuation, quotes included, and every piece
/// with a glob character is a candidate.
fn glob_reaches(command: &str, area: &Path, home: &Path) -> bool {
    let Some(area) = area.to_str() else {
        return true;
    };
    let Some(home) = home.to_str() else {
        return true;
    };
    // `literal` is a glob word up to its first glob character; `tildes` are
    // the leading spellings of the account home that the shell would expand.
    let reaches = |literal: &str, tildes: &[&str]| {
        let prefix = tildes
            .iter()
            .find_map(|t| literal.strip_prefix(t).map(|r| format!("{home}{r}")))
            .unwrap_or_else(|| literal.to_string());
        prefix.starts_with('/') && (area.starts_with(&prefix) || prefix.starts_with(area))
    };
    if let Some(words) = quoted_glob_words(command) {
        return words.iter().any(|w| {
            let tilde: &[&str] = if w.tilde { &["~"] } else { &[] };
            w.glob_at.is_some_and(|at| reaches(&w.value[..at], tilde))
        });
    }
    command
        .split(|c: char| c.is_whitespace() || "<>|;&()'\"`=".contains(c))
        .any(|t| {
            t.find(['*', '?', '['])
                .is_some_and(|at| reaches(&t[..at], &["${HOME}", "$HOME", "~"]))
        })
}

/// A shell word of the precise path, after quote removal.
#[derive(Default)]
struct Word {
    value: String,
    /// The spelling holds a single quote or a backslash.
    quoted: bool,
    /// The word starts with an unquoted `~`.
    tilde: bool,
    /// Byte offset in `value` of the first unquoted `*` `?` `[`.
    glob_at: Option<usize>,
}

/// The words of `command` when the precise path of [`glob_reaches`] applies
/// (its conditions (i) and (ii)), `None` otherwise. A single quote that is
/// never closed is dropped and what follows it is read as unquoted.
fn quoted_glob_words(command: &str) -> Option<Vec<Word>> {
    if command.contains(['$', '`', '#']) {
        return None;
    }
    let mut commands: Vec<Vec<Word>> = vec![Vec::new()];
    let mut word: Option<Word> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | ';' | '|' | '&' => {
                if c == '&' && chars.next_if_eq(&'&').is_none() {
                    return None;
                }
                if c == '|' && chars.peek() == Some(&'&') {
                    return None;
                }
                if let Some(w) = word.take() {
                    commands.last_mut()?.push(w);
                }
                if !matches!(c, ' ' | '\t') {
                    commands.push(Vec::new());
                }
            }
            '<' | '>' | '(' | ')' | '{' | '}' => return None,
            '\'' => {
                let w = word.get_or_insert_with(Word::default);
                w.quoted = true;
                if chars.clone().any(|q| q == '\'') {
                    w.value.extend(chars.by_ref().take_while(|&q| q != '\''));
                }
            }
            '"' => {
                // Bash does not glob inside double quotes. Without `$`, a
                // backtick (rejected above) or a backslash the text is literal;
                // an unterminated or backslash-bearing one is undetermined.
                let w = word.get_or_insert_with(Word::default);
                w.quoted = true;
                if !chars.clone().any(|q| q == '"') {
                    return None;
                }
                for q in chars.by_ref() {
                    match q {
                        '"' => break,
                        '\\' => return None,
                        _ => w.value.push(q),
                    }
                }
            }
            '\\' => match chars.next() {
                // Line continuation: the shell removes both characters.
                Some('\n') => {
                    if let Some(w) = word.as_mut() {
                        w.quoted = true;
                    }
                }
                Some('<' | '>' | '(' | ')' | '{' | '}' | '&') => return None,
                next => {
                    let w = word.get_or_insert_with(Word::default);
                    w.quoted = true;
                    w.value.extend(next);
                }
            },
            _ => {
                let w = word.get_or_insert_with(Word::default);
                if c == '~' && w.value.is_empty() && !w.quoted {
                    w.tilde = true;
                }
                if matches!(c, '*' | '?' | '[') && w.glob_at.is_none() {
                    w.glob_at = Some(w.value.len());
                }
                w.value.push(c);
            }
        }
    }
    if let Some(w) = word {
        commands.last_mut()?.push(w);
    }
    if !commands.iter().all(|words| in_read_table(words)) {
        return None;
    }
    Some(commands.into_iter().flatten().collect())
}

/// Whether one simple command is in the fixed table of the precise path: the
/// command word spelled without quotes or backslashes, and after it only the
/// listed `-` words, spelled exactly. An empty command (blank line, trailing
/// `;`) runs nothing and passes.
fn in_read_table(words: &[Word]) -> bool {
    let Some((head, mut args)) = words.split_first() else {
        return true;
    };
    if head.quoted {
        return false;
    }
    let options: &[&str] = match head.value.as_str() {
        "cd" | "ls" | "cat" => &[],
        "wc" => &["-l"],
        "uniq" => &["-c"],
        "sort" => &["-r", "-n", "-rn", "-u"],
        "head" | "tail" => &["-n"],
        "grep" => &[
            "-h", "-o", "-ho", "-i", "-n", "-l", "-w", "-r", "-E", "-F", "-e", "--",
        ],
        "git" => {
            let Some((sub, rest)) = args.split_first() else {
                return false;
            };
            if sub.quoted || sub.value != "grep" {
                return false;
            }
            args = rest;
            &[
                "-h", "-o", "-ho", "-i", "-n", "-l", "-w", "-E", "-F", "-e", "--",
            ]
        }
        _ => return false,
    };
    let counts = matches!(head.value.as_str(), "head" | "tail");
    args.iter().filter(|w| w.value.starts_with('-')).all(|w| {
        let number =
            counts && w.value.len() > 1 && w.value[1..].bytes().all(|b| b.is_ascii_digit());
        !w.quoted && (number || options.contains(&w.value.as_str()))
    })
}
