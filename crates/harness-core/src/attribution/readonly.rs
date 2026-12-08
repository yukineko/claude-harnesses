//! Allow-listed programs that are read-only only WITHOUT certain options
//! (an option that writes a file or runs a program). Unsure = not read-only.

/// `a` is a short-option cluster (`-x`, `-abc`, not `--long`) holding one of
/// `letters`. An option argument glued to its flag (`-Ofoo`) is covered too.
fn short_cluster_has(a: &str, letters: &[char]) -> bool {
    a.starts_with('-') && !a.starts_with("--") && a[1..].chars().any(|c| letters.contains(&c))
}

/// A path-qualified program (`./cat`, `bin/jq`) is a repo-local script that
/// can do anything. Sole exception: an installed plugin binary under the home
/// plugin cache (`~/.claude/plugins/cache/...`, never repo-local) invoked as
/// `<tdd|reviewgate|donegate> skip`. The shell parser has already expanded a
/// leading `~` to HOME; no readable HOME means no exception (restrictive side).
pub(super) fn installed_plugin_skip(first: &str, rest: &[&str]) -> bool {
    let Some(prefix) = std::env::var_os("HOME")
        .and_then(|h| h.into_string().ok())
        .filter(|h| h.starts_with('/'))
        .map(|h| format!("{}/.claude/plugins/cache/", h.trim_end_matches('/')))
    else {
        return false;
    };
    let base = first.rsplit('/').next().unwrap_or(first);
    first.starts_with(&prefix)
        && !first.split('/').any(|seg| seg == "..")
        && matches!(base, "tdd" | "reviewgate" | "donegate")
        && rest.get(1) == Some(&"skip")
}

/// Whether `prog` (one of `less`, `file`, `tree`, `rg`, `git`) with `rest`
/// (program name included as `rest[0]`) is provably read-only. Long options
/// are matched by PREFIX (GNU-style abbreviation); a short option may sit
/// inside a cluster (`-ao out`).
///
/// - less: `-o`/`-O`/`--log-file`/`--LOG-FILE` write a file.
/// - file: `-C`/`--compile` write a `.mgc` file.
/// - tree: `-o` writes a file.
/// - rg: `--pre` / `--hostname-bin` run a program.
/// - git: `-c k=v` (`core.pager`, `core.fsmonitor`, an external diff) and
///   `--config-env`/`--exec-path` can run a program; `--output` (and any
///   abbreviation down to `--ou`) writes a file; `git grep -O<pager>` /
///   `--open-files-in-pager` runs a program.
pub(super) fn guarded_read_only(prog: &str, rest: &[&str]) -> bool {
    let args = &rest[1..];
    match prog {
        "less" => !args.iter().any(|a| {
            short_cluster_has(a, &['o', 'O'])
                || a.starts_with("--l")
                || a.starts_with("--L")
                // `+cmd` is a startup command; `+!cmd` runs a shell command.
                || a.starts_with('+')
        }),
        "file" => !args
            .iter()
            .any(|a| short_cluster_has(a, &['C']) || a.starts_with("--c")),
        "tree" => !args
            .iter()
            // `-R` re-runs in each directory with `-o 00Tree.html` (writes files).
            .any(|a| short_cluster_has(a, &['o', 'R']) || a.starts_with("--o")),
        "rg" => !args
            .iter()
            .any(|a| a.starts_with("--pre") || a.starts_with("--host")),
        "git" => {
            let mut it = args.iter();
            let sub = loop {
                match it.next() {
                    Some(&"-c") => return false,
                    Some(&"-C") => {
                        it.next();
                    }
                    // Global options whose value is the NEXT word (--opt value);
                    // the --opt=value form carries its value inline.
                    Some(&("--namespace" | "--git-dir" | "--work-tree" | "--super-prefix")) => {
                        it.next();
                    }
                    Some(a)
                        if [
                            "--namespace=",
                            "--git-dir=",
                            "--work-tree=",
                            "--super-prefix=",
                        ]
                        .iter()
                        .any(|p| a.starts_with(p)) => {}
                    // Known value-less global flags.
                    Some(
                        &("--no-pager"
                        | "-p"
                        | "--paginate"
                        | "-P"
                        | "--bare"
                        | "--no-optional-locks"
                        | "--literal-pathspecs"
                        | "--glob-pathspecs"
                        | "--noglob-pathspecs"
                        | "--icase-pathspecs"
                        | "--no-replace-objects"),
                    ) => {}
                    // Unknown dash option (incl. --exec-path / --config-env /
                    // --list-cmds, whose value arity is uncertain): the real
                    // subcommand cannot be located, so fail closed.
                    Some(a) if a.starts_with('-') => return false,
                    other => break other,
                }
            };
            matches!(
                sub.copied(),
                Some(
                    "diff"
                        | "show"
                        | "log"
                        | "status"
                        | "blame"
                        | "grep"
                        | "ls-files"
                        | "cat-file"
                        | "rev-parse"
                        | "shortlog"
                        | "describe"
                )
            ) && !args.iter().any(|a| a.starts_with("--ou"))
                && !(sub.copied() == Some("grep")
                    && args
                        .iter()
                        .any(|a| short_cluster_has(a, &['O']) || a.starts_with("--o")))
        }
        _ => false,
    }
}
