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
