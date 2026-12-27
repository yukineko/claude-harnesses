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
/// no adjacency and no per-language parsing. A *home token* is `~` at a word start (not `HEAD~1`; bare, or `~<name>` of the
/// own account / an unresolvable name; another account's `~<name>` is not home), or `home`/`homedir` (any case) as a whole identifier, not `account_home` (`$HOME`, `${HOME:-x}`, `environ["HOME"]`, `ENV{HOME}`, `homedir(`,
/// `Path.home`, `Dir.home`), `expanduser`, `getpw*`. A *state reference* is the component
/// itself or a prefix of at least two chars at a path-component start directly followed by a glob char
/// (`.f*`, `.fd?`, `.f[d]`; a bare `.*` is a regex, not a state reference).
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
    let names_state = comps
        .iter()
        .any(|c| norm.contains(c.as_str()) || names_state_glob(&norm, c));
    (names_state && has_home_token(&norm)).then(|| {
        "the Bash command names the home and the state dir, in any spelling (backlog f18a1bc5)"
            .to_string()
    })
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// A glob form of the state component: a prefix of `comp` with at least two chars (`.f`, never
/// a bare `.`) directly followed by `* ? [ {`, at a path-component start (start of text,
/// whitespace, `/` or `~`; quotes are already stripped). So `~/.f*` counts, regex `.*` and
/// `foo.f*` do not.
fn names_state_glob(norm: &str, comp: &str) -> bool {
    (2..comp.len())
        .filter(|&n| comp.is_char_boundary(n))
        .any(|n| {
            ['*', '?', '[', '{'].iter().any(|g| {
                let pat = format!("{}{g}", &comp[..n]);
                norm.match_indices(&pat).any(|(i, _)| {
                    norm[..i]
                        .chars()
                        .next_back()
                        .is_none_or(|p| p.is_whitespace() || matches!(p, '/' | '~'))
                })
            })
        })
}

/// `home` / `homedir` (any case) as a whole identifier, not inside `account_home`, `homepage`.
fn has_home_word(norm: &str) -> bool {
    let lower = norm.to_ascii_lowercase();
    ["homedir", "home"].iter().any(|w| {
        lower.match_indices(w).any(|(i, _)| {
            !lower[..i].chars().next_back().is_some_and(is_ident)
                && !lower[i + w.len()..].chars().next().is_some_and(is_ident)
        })
    })
}

/// `~` only at a word start (so `HEAD~1`, `main~2` are not home).
fn tilde_at_word_start(norm: &str, i: usize) -> bool {
    norm[..i].chars().next_back().is_none_or(|p| {
        p.is_whitespace()
            || matches!(
                p,
                '=' | ':' | '(' | ';' | '|' | '&' | '>' | '<' | ',' | '[' | '{'
            )
    })
}

fn has_home_token(norm: &str) -> bool {
    let lower = norm.to_ascii_lowercase();
    if has_home_word(norm) || ["expanduser", "getpw"].iter().any(|w| lower.contains(w)) {
        return true;
    }
    let acct = harness_core::config::account_home();
    norm.match_indices('~')
        .filter(|&(i, _)| tilde_at_word_start(norm, i))
        .any(|(i, _)| {
            let name: String = norm[i + 1..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
                .collect();
            name.is_empty()
                || !matches!((crate::tilde_user::home_of(&name), &acct),
                    (Some(h), Some(a)) if std::path::Path::new(&h) != a.as_path())
        })
}

#[cfg(test)]
mod token_tests {
    use super::*;

    #[test]
    fn home_word_whole_identifier_only() {
        for t in [
            "$HOME/x",
            "${HOME:-a}",
            "environ[HOME]",
            "Path.home()",
            "Dir.home",
            "os.homedir()",
            "cd home",
        ] {
            assert!(has_home_word(t), "{t}");
        }
        for t in ["account_home", "homepage", "home_dir", "myhome"] {
            assert!(!has_home_word(t), "{t}");
        }
    }

    #[test]
    fn tilde_needs_word_start() {
        assert!(!has_home_token("git show HEAD~1"));
        assert!(!has_home_token("git diff main~2 -- x"));
        assert!(has_home_token("echo ~/x"));
        assert!(has_home_token("a=~/x"));
        assert!(has_home_token("(~/x)"));
    }

    #[test]
    fn state_glob_needs_prefix_and_component_start() {
        assert!(names_state_glob("ls ~/.f*", ".fde"));
        assert!(names_state_glob("ls .fd?", ".fde"));
        assert!(names_state_glob(".f[d]e", ".fde"));
        assert!(!names_state_glob("grep .* x", ".fde"));
        assert!(!names_state_glob("grep .? x", ".fde"));
        assert!(!names_state_glob("foo.f* x", ".fde"));
    }
}
