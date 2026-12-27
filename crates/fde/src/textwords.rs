//! Two text-vs-code judgements the gate's Bash check shares (fde-gate-fp R2 / R4). Split
//! out of `gate.rs`, which is at its line cap. Both are restrictive: anything not
//! provably text answers `false`, and the gate then applies its stricter rule.

/// Programs whose arguments are text, never a path they write or a script they run:
/// a command made only of these (every word resolved, see [`names_area_only_as_text`])
/// that merely contains the state dir path inside an argument is not touching it.
/// Deliberately tiny and exact-name (no path, no wrapper, no interpreter: `bash -c`,
/// `python3 -c`, `eval`, `xargs`, `sed`, `dd`, `mv` ... are absent so their quoted
/// scripts still count as naming the path).
const TEXT_ARG_PROGRAMS: &[&str] = &["echo", "printf", "backlog"];

/// True when `command` lexes, every word of every simple command is a literal (no
/// `$`, backtick, brace or glob, which could run something), and each simple command is
/// `echo` / `printf` / `backlog ...` / `git commit ...` (the program word is first and
/// exact; `git` only with `commit` right after it, no global option). Anything else,
/// or an undeterminable lex, is `false` (the substring rule applies).
pub(crate) fn names_area_only_as_text(command: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return false;
    };
    !cmds.is_empty()
        && cmds.iter().all(|words| {
            let Some(resolved) = words
                .iter()
                .map(|w| w.as_deref())
                .collect::<Option<Vec<&str>>>()
            else {
                return false;
            };
            match resolved.as_slice() {
                [prog, ..] if TEXT_ARG_PROGRAMS.contains(prog) => true,
                ["git", "commit", ..] => true,
                _ => false,
            }
        })
}

/// Programs that run text they read as shell commands; a here-document body
/// fed to one is not data.
pub(crate) const SHELL_CONSUMERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "csh", "tcsh", "fish", "ash", "busybox", "eval", "source",
    ".", "ssh", "su", "script", "expect",
];

/// `stripped` (a command with its inert here-document bodies removed) can
/// keep them removed: it lexes, every word of every simple command resolves
/// to a literal, and none is a [`SHELL_CONSUMERS`] program. Undeterminable
/// (does not lex) is `false`.
pub(crate) fn bodies_are_data(stripped: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(stripped) else {
        return false;
    };
    cmds.iter().flatten().all(|w| match w {
        Some(w) => !SHELL_CONSUMERS.contains(&w.rsplit('/').next().unwrap_or(w)),
        None => false,
    })
}

/// Home-relative spellings (`~/rest`, `$HOME/rest`, `${HOME}/rest`) of the `paths` that lie
/// under the account home. An interpreter program string (`python3 -c`, `perl -e`, `awk`,
/// `node -e`, `ruby -e`) expands these itself (shell-out, `expanduser`, `File.expand_path`),
/// so the gate matches them as plain command text exactly like the absolute spelling, with
/// the same consequence. No per-language parsing: any occurrence anywhere in the text counts
/// (over-matching only denies more, CLAUDE.md section 3).
pub(crate) fn home_spellings<'a>(
    command: &str,
    paths: impl Iterator<Item = &'a std::path::PathBuf>,
) -> Vec<String> {
    let Some(home) = harness_core::config::account_home() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut rests = Vec::new();
    for a in paths {
        let Ok(rest) = a.strip_prefix(&home) else {
            continue;
        };
        let Some(rest) = rest.to_str().filter(|r| !r.is_empty()) else {
            continue;
        };
        for head in ["~", "$HOME", "${HOME}"] {
            out.push(format!("{head}/{rest}"));
        }
        rests.push(rest.to_string());
    }
    // `~<login name>/<rest>` (backlog 9aecb71c): the own name and any unresolvable name.
    out.extend(crate::tilde_user::text_spellings(command, &rests));
    out
}

/// Structural rule (backlog f18a1bc5, fail closed): does the command text name the account
/// home AND the state dir's first component (`.fde`) anywhere, however either is spelled?
///
/// Spelling-independent by construction: quotes and backslashes are stripped (so `"$HOME"/.fde`,
/// `~"/.fde"`, `.f"d"e` all read as `~/.fde`), then the text is judged by co-occurrence, with
/// no adjacency and no per-language parsing. A *home token* is `~` (bare, or `~<name>` of the
/// own account / an unresolvable name; another account's `~<name>` is not home), or any
/// case-insensitive `home` (`$HOME`, `${HOME:-x}`, `environ["HOME"]`, `ENV{HOME}`, `homedir(`,
/// `Path.home`, `Dir.home`), `expanduser`, `getpw*`. A *state reference* is the component
/// itself or a proper prefix of it directly followed by a glob char (`.f*`, `.*`, `.fd?`, `.f[d]`).
///
/// Over-matches on purpose (CLAUDE.md section 3): a program that merely prints both words is
/// read as a reference; purely textual commands without a `>` are let through (backlog e135216b
/// tracks the false positives). Not covered: a component assembled at run time (variables,
/// `chr()`, base64, string concatenation across a variable).
pub(crate) fn home_state_text(command: &str, paths: &[std::path::PathBuf]) -> Option<String> {
    // Purely textual commands (`echo`, `printf`, `backlog`, `git commit`) without any `>` can
    // only mention the path; with a `>` the redirect target may be a spelling bash does not
    // expand (`echo x > ~"/.fde/f"` is a cwd-relative `~/.fde/f` literal, which still lands
    // in the state dir whenever the cwd is the home), so that is judged as a reference.
    if !command.contains('>') && names_area_only_as_text(command) {
        return None;
    }
    let home = harness_core::config::account_home()?;
    let comps: Vec<String> = paths
        .iter()
        .filter_map(|a| a.strip_prefix(&home).ok())
        .filter_map(|r| {
            r.components()
                .next()?
                .as_os_str()
                .to_str()
                .map(str::to_string)
        })
        .collect();
    if comps.is_empty() {
        return None;
    }
    let norm: String = command
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '\\'))
        .collect();
    let names_state = comps.iter().any(|c| {
        norm.contains(c.as_str())
            || (1..c.len()).filter(|&n| c.is_char_boundary(n)).any(|n| {
                ['*', '?', '[', '{']
                    .iter()
                    .any(|g| norm.contains(&format!("{}{g}", &c[..n])))
            })
    });
    (names_state && has_home_token(&norm)).then(|| {
        "the Bash command names the home and the state dir, in any spelling (backlog f18a1bc5)"
            .to_string()
    })
}

fn has_home_token(norm: &str) -> bool {
    let lower = norm.to_ascii_lowercase();
    if ["home", "expanduser", "getpw"]
        .iter()
        .any(|w| lower.contains(w))
    {
        return true;
    }
    let acct = harness_core::config::account_home();
    norm.match_indices('~').any(|(i, _)| {
        let name: String = norm[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
            .collect();
        name.is_empty()
            || !matches!((crate::tilde_user::home_of(&name), &acct),
                (Some(h), Some(a)) if std::path::Path::new(&h) != a.as_path())
    })
}
