//! Working-directory tracking for the gate's Bash word check (backlog 738d2e91, review R33-1 /
//! R33-2). A child module of `bashwords`: it shares the lexer's private types.

use super::*;

// ---- backlog 738d2e91 (review R33-1 / R33-2): the working directory moves inside a command ----

/// A possible working directory of a simple command: the text a relative word is joined to
/// (relative to the hook cwd, or absolute; `""` is the hook cwd itself), or a directory the
/// gate cannot compute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cwd {
    Rel(String),
    Unknown,
}

pub(super) type CwdSet = Vec<Cwd>;

/// More possible directories than this collapse to {hook cwd, unknown}.
const MAX_CWD_SET: usize = 16;

/// What one simple command does to the working directory.
enum CdEffect {
    NotCd,
    /// `cd`/`pushd` to this literal (tilde-expanded) target.
    To(String),
    /// A directory change the gate cannot compute (`cd -`, `popd`, `cd $x`, `cd` with HOME
    /// unusable, a CDPATH lookup, an odd option).
    Opaque,
}

/// `base` + `rel` as a path text: an absolute `rel` wins, `.` keeps `base`.
pub(super) fn join_cwd(base: &str, rel: &str) -> String {
    if rel.starts_with('/') || base.is_empty() {
        rel.to_string()
    } else if rel == "." {
        base.to_string()
    } else {
        format!("{base}/{rel}")
    }
}

fn is_command_word(w: &Word) -> bool {
    w.redir == Redir::None && !is_assign_shape(w) && !KEYWORDS.contains(&word_text(w).as_str())
}

/// backlog c2b81054: `env -C DIR cmd` / `env --chdir=DIR cmd` runs `cmd` in `DIR`. `None`: the
/// segment has no such option; `Some(None)`: it has one the gate cannot compute (fail closed:
/// unknown cwd); `Some(Some(dir))`: the literal (tilde-expanded) directory.
fn env_chdir(ws: &[&Word], home: Option<&str>) -> Option<Option<String>> {
    if let Some(gi) = ws
        .iter()
        .position(|w| is_command_word(w) && word_text(w).rsplit('/').next() == Some("git"))
    {
        return git_chdir(&ws[gi + 1..], home);
    }
    let ei = ws
        .iter()
        .position(|w| is_command_word(w) && word_text(w).rsplit('/').next() == Some("env"))?;
    let mut i = ei + 1;
    while let Some(w) = ws.get(i) {
        let t = word_text(w);
        if !t.starts_with('-') || t == "--" {
            if is_assign_shape(w) {
                i += 1;
                continue;
            }
            break;
        }
        let attached = t
            .strip_prefix("--chdir=")
            .or_else(|| t.strip_prefix("-C").filter(|r| !r.is_empty()));
        let dir = match (attached, t.as_str()) {
            (Some(d), _) => Some((d.to_string(), i + 1)),
            (None, "-C" | "--chdir") => ws.get(i + 1).map(|d| (word_text(d), i + 2)),
            _ => None,
        };
        match dir {
            Some((d, next)) => {
                let lit = ws
                    .get(next - 1)
                    .is_some_and(|w| w.expansion.is_none() && !w.glob);
                let ok = lit && !d.is_empty() && !d.starts_with('-');
                return Some(
                    ok.then(|| match d.strip_prefix('~') {
                        Some(_) => home
                            .filter(|_| d == "~" || d.starts_with("~/"))
                            .map(|h| format!("{h}{}", &d[1..])),
                        None => Some(d),
                    })
                    .flatten(),
                );
            }
            None if t == "-C" || t == "--chdir" => return Some(None),
            None => i += if t == "-u" || t == "--unset" { 2 } else { 1 },
        }
    }
    None
}

/// `git [--no-pager] -C DIR sub ...` runs in `DIR` (same answer shape as [`env_chdir`]; more
/// than one `-C`, or a non-literal one, is a directory the gate cannot compute).
fn git_chdir(args: &[&Word], home: Option<&str>) -> Option<Option<String>> {
    let mut i = 0;
    let mut dir: Option<Option<String>> = None;
    while let Some(w) = args.get(i) {
        match word_text(w).as_str() {
            "--no-pager" => i += 1,
            "-C" => {
                let d = args.get(i + 1);
                let lit = d.filter(|d| d.expansion.is_none() && !d.glob && !d.chars.is_empty());
                let t = lit.map(|d| word_text(d)).filter(|t| !t.starts_with('-'));
                let t = match t {
                    Some(t) if t == "~" || t.starts_with("~/") => {
                        home.map(|h| format!("{h}{}", &t[1..]))
                    }
                    Some(t) if t.starts_with('~') => None,
                    other => other,
                };
                dir = Some(if dir.is_some() { None } else { t });
                i += 2;
            }
            _ => break,
        }
    }
    dir
}

/// The directory change simple command `ws` (the non-redirect words of one segment) makes.
fn cd_effect(ws: &[&Word], home: Option<&str>, cdpath: bool) -> CdEffect {
    let Some(mut ci) = ws.iter().position(|w| is_command_word(w)) else {
        return CdEffect::NotCd;
    };
    while matches!(word_text(ws[ci]).as_str(), "builtin" | "command") {
        ci += 1;
        while ws.get(ci).is_some_and(|w| word_text(w).starts_with('-')) {
            ci += 1;
        }
        if ci >= ws.len() {
            return CdEffect::NotCd;
        }
    }
    let name = word_text(ws[ci]);
    let is_pushd = match name.as_str() {
        "cd" => false,
        "pushd" => true,
        "popd" => return CdEffect::Opaque,
        _ => return CdEffect::NotCd,
    };
    let mut args = &ws[ci + 1..];
    while let Some(first) = args.first() {
        let t = word_text(first);
        let skip = if is_pushd {
            t == "--"
        } else {
            matches!(t.as_str(), "-L" | "-P" | "-e" | "-@" | "--")
        };
        if !skip {
            break;
        }
        args = &args[1..];
    }
    let Some(arg) = args.first() else {
        return match home {
            Some(h) if !h.is_empty() && !is_pushd => CdEffect::To(h.to_string()),
            _ => CdEffect::Opaque,
        };
    };
    let text = word_text(arg);
    if text.starts_with('-') || (is_pushd && text.starts_with('+')) || arg.glob {
        return CdEffect::Opaque;
    }
    let path = if arg.expansion.is_some() {
        let rest = text
            .strip_prefix("${HOME}")
            .or_else(|| text.strip_prefix("$HOME"));
        match (rest, home) {
            (Some(r), Some(h))
                if !h.is_empty()
                    && (r.is_empty() || r.starts_with('/'))
                    && !r.contains(['$', '`', '{', '*', '?', '[']) =>
            {
                format!("{h}{r}")
            }
            _ => return CdEffect::Opaque,
        }
    } else {
        match expand_tilde(&arg.chars, home) {
            Ok(p) if !p.is_empty() => p,
            _ => return CdEffect::Opaque,
        }
    };
    let dotted = path == "."
        || path == ".."
        || path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with('/');
    if cdpath && !dotted {
        return CdEffect::Opaque;
    }
    CdEffect::To(path)
}

/// The possible working directories of every simple command (segment). Monotone: a `cd` may
/// fail, so the directory before it stays possible; every directory a `cd` can reach from a
/// possible one is added. A command with a group / subshell / substitution / loop / function
/// (the lexer cannot scope a `cd` there, and a loop body or function can run before the
/// `cd` text) applies every directory to every segment.
pub(super) fn cwd_sets(
    words: &[Word],
    command: &str,
    home: Option<&str>,
) -> std::collections::BTreeMap<usize, CwdSet> {
    let mut by_seg: std::collections::BTreeMap<usize, Vec<&Word>> = Default::default();
    for w in words {
        by_seg.entry(w.seg).or_default().push(w);
    }
    // `HOME` / `CDPATH` assigned in the command change what `cd` / `~` mean.
    let assigns = |name: &str| {
        words.iter().any(|w| {
            let t = word_text(w);
            t.strip_prefix(name)
                .is_some_and(|r| r.starts_with('=') || r.starts_with("+="))
                || (t == name && !w.glob)
        })
    };
    let home = if assigns("HOME") { None } else { home };
    let cdpath = assigns("CDPATH") || std::env::var_os("CDPATH").is_some_and(|v| !v.is_empty());
    let structured = command.contains(['(', ')', '{', '}', '`'])
        || words
            .iter()
            .any(|w| COMPOUND_KEYWORDS.contains(&word_text(w).as_str()));
    let mut cur: CwdSet = vec![Cwd::Rel(String::new())];
    let mut sets = std::collections::BTreeMap::new();
    for (seg, ws) in &by_seg {
        sets.insert(*seg, cur.clone());
        let plain: Vec<&Word> = ws
            .iter()
            .copied()
            .filter(|w| w.redir == Redir::None)
            .collect();
        let reach: Vec<Cwd> = match cd_effect(&plain, home, cdpath) {
            CdEffect::NotCd => continue,
            CdEffect::Opaque => vec![Cwd::Unknown],
            CdEffect::To(t) => cur
                .iter()
                .map(|c| match c {
                    Cwd::Rel(p) => Cwd::Rel(join_cwd(p, &t)),
                    Cwd::Unknown => Cwd::Unknown,
                })
                .collect(),
        };
        for c in reach {
            if !cur.contains(&c) {
                cur.push(c);
            }
        }
        if cur.len() > MAX_CWD_SET {
            cur = vec![Cwd::Unknown, Cwd::Rel(String::new())];
        }
    }
    if structured {
        for v in sets.values_mut() {
            *v = cur.clone();
        }
    }
    for (seg, ws) in &by_seg {
        let plain: Vec<&Word> = ws
            .iter()
            .copied()
            .filter(|w| w.redir == Redir::None)
            .collect();
        let Some(dir) = env_chdir(&plain, home) else {
            continue;
        };
        let base = sets.get(seg).cloned().unwrap_or_default();
        let moved = base
            .iter()
            .map(|c| match (c, &dir) {
                (Cwd::Rel(p), Some(d)) => Cwd::Rel(join_cwd(p, d)),
                _ => Cwd::Unknown,
            })
            .collect();
        sets.insert(*seg, moved);
    }
    sets
}

/// `wp` as it reads when the command runs in directory `p` instead of the hook cwd; `None`
/// when `p` does not change it.
fn path_under(p: &str, wp: &WordPath) -> Option<WordPath> {
    let join_prefix = |s: &str| -> String {
        if s.is_empty() || s.starts_with('/') {
            s.to_string()
        } else {
            join_cwd(p, s)
        }
    };
    match wp {
        WordPath::Literal { spelled, path } if !path.starts_with('/') => Some(WordPath::Literal {
            spelled: spelled.clone(),
            path: join_cwd(p, path),
        }),
        WordPath::Glob { spelled, pattern } if !pattern.starts_with('/') => {
            if p.starts_with('/')
                || p.contains(['*', '?', '[', '\\'])
                || p.split('/').any(|c| c == "..")
            {
                Some(opaque_deny(format!(
                    "the Bash glob `{spelled}` runs after a `cd` to `{p}`, which the fde gate \
                     cannot confine to the cwd subtree"
                )))
            } else {
                Some(WordPath::Glob {
                    spelled: spelled.clone(),
                    pattern: join_cwd(p, pattern),
                })
            }
        }
        WordPath::Unresolvable {
            why,
            kind: Unres::Other,
            prefixes,
            write,
        } => {
            let np: Vec<String> = prefixes.iter().map(|s| join_prefix(s)).collect();
            (np != *prefixes).then(|| WordPath::Unresolvable {
                why: why.clone(),
                kind: Unres::Other,
                prefixes: np,
                write: *write,
            })
        }
        _ => None,
    }
}

/// `paths` (the judgement of a child-shell payload run in segment `seg`) again for every other
/// directory the segment may run in. Under an unknown directory the payload text is judged as
/// if it followed a `cd` to an uncomputable target (R36-2: only its delete / write / move verb
/// operands, redirect targets and worktree-rewriting git subcommands are denied, as for the
/// outer command), so `bash -c 'cargo test'` is no longer denied whole.
pub(super) fn paths_in_other_cwds(
    paths: Vec<WordPath>,
    set: &[Cwd],
    payload: &str,
    home: Option<&str>,
    depth: usize,
    out: &mut Vec<WordPath>,
) {
    for c in set {
        match c {
            Cwd::Rel(p) if p.is_empty() => {}
            Cwd::Rel(p) => out.extend(paths.iter().filter_map(|wp| path_under(p, wp))),
            Cwd::Unknown => {
                let probe = format!("cd $__fde_unknown_cwd__\n{payload}");
                out.extend(word_paths_at(&probe, home, depth));
            }
        }
    }
}

/// What a simple command can do to filesystem entries named relative to an unknown cwd
/// (backlog 738d2e91, review R35-1: a subcommand word such as cargo `build` or git `commit` is
/// not a path, so only verbs that delete / write / move entries make a word a write path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UnkVerb {
    /// The words of this command are not taken as write paths: a [`NOPATH_COMMANDS`] name, a
    /// git subcommand such as add / commit / merge, or one of [`unk_verb`]'s own branches with
    /// no writing flag. This does not mean the command writes nothing: the build and run tools
    /// in the list write files of their own under the cwd, and some forms that write a named
    /// path are still `NoPath` (the residual list on [`NOPATH_COMMANDS`]).
    NoPath,
    /// Deletes / writes / moves the entries its operands name: every relative non-option
    /// operand after the command word is a write path.
    Operands,
    /// Rewrites cwd entries without naming them (`git clean`, `git reset --hard`,
    /// `git checkout`, `git restore`, `git stash`, `git rm` ...): denied whole.
    Opaque,
}

/// The [`UnkVerb`] of each segment's command (leading assignments / keywords skipped).
pub(super) fn segment_unk_verbs(words: &[Word]) -> std::collections::HashMap<usize, UnkVerb> {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let is_assign = |w: &Word| {
        w.chars
            .iter()
            .position(|&(c, q)| c == '=' && !q)
            .is_some_and(|k| {
                k > 0
                    && w.chars[..k]
                        .iter()
                        .all(|&(c, q)| !q && (c.is_ascii_alphanumeric() || c == '_'))
            })
    };
    let mut seg_words: std::collections::BTreeMap<usize, Vec<&Word>> = Default::default();
    for w in words.iter().filter(|w| w.redir == Redir::None) {
        seg_words.entry(w.seg).or_default().push(w);
    }
    let mut out = std::collections::HashMap::new();
    for (seg, ws) in seg_words {
        let skipped = |w: &Word| {
            w.expansion.is_none() && (is_assign(w) || KEYWORDS.contains(&literal(w).as_str()))
        };
        let env_named = ws
            .iter()
            .take_while(|w| skipped(w))
            .any(|w| assigns_output_dir(w));
        let mut rest = ws.iter().copied().skip_while(|w| skipped(w));
        let Some(cmd) = rest.next() else { continue };
        let rest: Vec<&Word> = rest.collect();
        out.insert(seg, unk_verb(cmd, &rest, env_named));
    }
    out
}

/// Verbs whose non-option operands are the filesystem entries they delete, write or move.
const OPERAND_VERBS: &[&str] = &[
    "rm", "rmdir", "unlink", "mv", "cp", "ln", "install", "touch", "mkdir", "tee", "truncate",
    "dd", "chmod", "chown", "chgrp", "rsync", "scp", "shred", "mkfifo", "mknod", "patch", "tar",
    "unzip", "zip", "gzip", "gunzip", "bzip2", "xz", "ed", "ex", "vi", "vim", "nano", "xargs",
];

/// Commands that neither [`OPERAND_VERBS`] nor a branch of [`unk_verb`] covers and whose
/// operands are not write paths under an unknown cwd.
const NOPATH_EXTRA: &[&str] = &["cargo", "npm", "python3", "bash", "sh", "for"];

/// The allow list of the unknown-cwd rule: every [`READ_ONLY_COMMANDS`] entry (concatenated
/// here, so the two cannot drift) plus [`NOPATH_EXTRA`]. A name outside it is `Operands`.
///
/// `cargo`, `npm` and `python3` are `Operands` instead when the call names an output path
/// (backlog 146dadd3, [`names_output`] and [`assigns_output_dir`]): cargo `--target-dir` /
/// `--artifact-dir` / `--out-dir` / `--manifest-path` / `--config`; npm `--prefix` / `-C`;
/// python3 `-m venv` (also `-mvenv`, `-Im venv`, and an `-m` value that is missing or holds an
/// expansion); a `CARGO_TARGET_DIR` or `npm_config_prefix` prefix assignment (also through
/// `env`).
///
/// Residual forms that write a named path and stay `NoPath`: `cargo -C` (nightly);
/// `cargo new` / `init` / `vendor` / `install --root`; `npm pack --pack-destination` and
/// abbreviated npm long options (whether npm accepts them is unconfirmed); `python3 -m pip`
/// (`--target` / `-t` / `--prefix` / `-d`), `-m virtualenv`, `-c`; a lone unquoted expansion
/// that becomes an option (`cargo build ${ARGS}`); `export` / `declare -x` of
/// `CARGO_TARGET_DIR` / `npm_config_prefix` before the call
/// (`export CARGO_TARGET_DIR=d && cargo build`; `export` stays `NoPath`).
const NOPATH_COMMANDS: [&str; READ_ONLY_COMMANDS.len() + NOPATH_EXTRA.len()] = {
    let mut out = [""; READ_ONLY_COMMANDS.len() + NOPATH_EXTRA.len()];
    let mut i = 0;
    while i < out.len() {
        out[i] = if i < READ_ONLY_COMMANDS.len() {
            READ_ONLY_COMMANDS[i]
        } else {
            NOPATH_EXTRA[i - READ_ONLY_COMMANDS.len()]
        };
        i += 1;
    }
    out
};

/// An assignment word that sets where cargo or npm writes.
fn assigns_output_dir(w: &Word) -> bool {
    is_assign_shape(w)
        && word_text(w).split_once('=').is_some_and(|(n, _)| {
            n == "CARGO_TARGET_DIR" || n.eq_ignore_ascii_case("npm_config_prefix")
        })
}

/// Whether the arguments of `cargo` / `npm` / `python3` name a path the tool writes. The
/// presence of a cargo / npm option is enough, so a value that is missing or holds an
/// expansion counts too.
fn names_output(name: &str, args: &[&Word]) -> bool {
    let long = |t: &str, opt: &str| {
        t.strip_prefix(opt)
            .is_some_and(|r| r.is_empty() || r.starts_with('='))
    };
    match name {
        "cargo" => args.iter().any(|w| {
            let t = word_text(w);
            [
                "--target-dir",
                "--artifact-dir",
                "--out-dir",
                "--manifest-path",
                "--config",
            ]
            .iter()
            .any(|o| long(&t, o))
        }),
        "npm" => args.iter().any(|w| {
            let t = word_text(w);
            long(&t, "--prefix") || t.starts_with("-C")
        }),
        "python3" => python_runs_venv(args),
        _ => false,
    }
}

/// Whether python's own `-m` names `venv`, or a module that cannot be read (missing, or
/// holding an expansion or glob). The scan stops where python's options end (`-c`, `-m`, `--`,
/// `-`, or a literal script name).
fn python_runs_venv(args: &[&Word]) -> bool {
    let mut it = args.iter();
    while let Some(w) = it.next() {
        let readable = w.expansion.is_none() && !w.glob;
        let t = word_text(w);
        if t == "--check-hash-based-pycs" {
            it.next();
            continue;
        }
        if t == "--" || t == "-" {
            return false;
        }
        if t.starts_with("--") {
            continue;
        }
        let Some(cluster) = t.strip_prefix('-') else {
            if readable {
                return false;
            }
            continue;
        };
        // The first letter that takes an argument consumes the rest of the word.
        let Some(k) = cluster.find(['c', 'm', 'W', 'X']) else {
            continue;
        };
        let (flag, attached) = cluster[k..].split_at(1);
        match flag {
            "c" => return false,
            "m" if attached.is_empty() => {
                return it
                    .next()
                    .is_none_or(|v| v.expansion.is_some() || v.glob || word_text(v) == "venv");
            }
            "m" => return !readable || attached == "venv",
            _ if attached.is_empty() => {
                it.next();
            }
            _ => {}
        }
    }
    false
}

/// Classify one command for the unknown-cwd rule. An unresolvable command word, an unparsable
/// wrapper or git prefix is write-capable (fail closed). A command that is none of the listed
/// verbs and has no branch of its own is `Operands` unless it is in [`NOPATH_COMMANDS`].
/// `env_named`: a prefix assignment of the command names an output directory.
fn unk_verb(cmd: &Word, rest: &[&Word], env_named: bool) -> UnkVerb {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let plain = |w: &Word| w.expansion.is_none() && !w.glob;
    if cmd.expansion.is_some() {
        return UnkVerb::Operands;
    }
    let lit = literal(cmd);
    let name = lit.rsplit('/').next().unwrap_or("");
    if WRAPPERS.contains(&name) {
        return match unk_peel(name, rest) {
            Some((inner, inner_rest)) => {
                // The words between `env` and the command it runs.
                let env_named = env_named
                    || (name == "env"
                        && rest
                            .iter()
                            .take_while(|w| !std::ptr::eq(**w, inner))
                            .any(|w| assigns_output_dir(w)));
                unk_verb(inner, inner_rest, env_named)
            }
            None => UnkVerb::Operands,
        };
    }
    if matches!(name, "cargo" | "npm" | "python3") && (env_named || names_output(name, rest)) {
        return UnkVerb::Operands;
    }
    if OPERAND_VERBS.contains(&name) {
        return UnkVerb::Operands;
    }
    let any = |f: &dyn Fn(&str) -> bool| rest.iter().any(|w| !plain(w) || f(&literal(w)));
    match name {
        "sed" | "gsed" => {
            // A superset of "expansion / glob anywhere, or an in-place flag": the allowlist
            // lets input files hold expansions and `-e -i` pass, which are kept refused here.
            if any(&|t| {
                t.starts_with("--in-place")
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains('i'))
            }) || !sed_is_read_only(rest)
            {
                UnkVerb::Operands
            } else {
                UnkVerb::NoPath
            }
        }
        "perl" => {
            if rest.iter().any(|w| {
                let t = literal(w);
                plain(w) && t.starts_with('-') && !t.starts_with("--") && t.contains('i')
            }) {
                UnkVerb::Operands
            } else {
                UnkVerb::NoPath
            }
        }
        "find" => {
            const EFFECTS: &[&str] = &[
                "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf",
                "-fls",
            ];
            if any(&|t| EFFECTS.contains(&t)) {
                UnkVerb::Operands
            } else {
                UnkVerb::NoPath
            }
        }
        "curl" | "wget" => {
            if any(&|t| {
                t.starts_with("-o")
                    || t.starts_with("-O")
                    || t.starts_with("-P")
                    || t.starts_with("--output")
                    || t.starts_with("--directory-prefix")
            }) {
                UnkVerb::Operands
            } else {
                UnkVerb::NoPath
            }
        }
        "git" => git_unk_verb(rest),
        _ => {
            // Unknown command (possibly a wrapper of a writer, fde-gate-fp R5): later argv
            // holding a WRITERS name AND an unresolvable word is write-capable, even for a
            // NOPATH_COMMANDS name. Otherwise only that list is `NoPath`.
            let names_writer = rest
                .iter()
                .any(|w| plain(w) && WRITERS.contains(&literal(w).as_str()));
            let wraps_writer = names_writer && rest.iter().any(|w| w.expansion.is_some());
            if !wraps_writer && NOPATH_COMMANDS.contains(&name) {
                UnkVerb::NoPath
            } else {
                UnkVerb::Operands
            }
        }
    }
}

/// The subcommand of a `git` invocation (`args` = the words after `git`) and the words after it.
enum GitSub<'a, 'b> {
    /// Bare `git`.
    Bare,
    /// A subcommand word or a global option value that cannot be resolved.
    Unparsed,
    Sub(String, &'a [&'b Word]),
}

/// Skip `--no-pager`, `--paginate`, `-P`, `-C <path>` and `-c <kv>` before the subcommand.
fn git_sub<'a, 'b>(args: &'a [&'b Word]) -> GitSub<'a, 'b> {
    let mut args = args;
    loop {
        let Some((first, tail)) = args.split_first() else {
            return GitSub::Bare;
        };
        if first.expansion.is_some() || first.glob {
            return GitSub::Unparsed;
        }
        match word_text(first).as_str() {
            "--no-pager" | "--paginate" | "-P" => args = tail,
            "-C" | "-c" => match tail.split_first() {
                Some((v, after)) if v.expansion.is_none() && !v.glob => args = after,
                _ => return GitSub::Unparsed,
            },
            t => return GitSub::Sub(t.to_string(), tail),
        }
    }
}

/// `git clean` that only lists (R36-2): `-n` / `--dry-run` present and no `-f` / `--force` /
/// `-i` / `-x` / `-X` (short flags may be clustered). Any unresolvable word, or any other
/// option shape, is not a dry run.
fn git_clean_is_dry_run(tail: &[&Word]) -> bool {
    let mut dry = false;
    for w in tail {
        if w.expansion.is_some() || w.glob {
            return false;
        }
        let t = word_text(w);
        if t == "--" {
            break;
        }
        if t == "--dry-run" {
            dry = true;
        } else if t.starts_with("--") {
            if t.starts_with("--force") || t == "--interactive" || t.starts_with("--exclude") {
                return false;
            }
        } else if let Some(cl) = t.strip_prefix('-') {
            if cl.contains(['f', 'i', 'x', 'X', 'e']) {
                return false;
            }
            dry |= cl.contains('n');
        }
    }
    dry
}

/// `git apply` that does not touch the worktree (R36-2): one of `--check` / `--stat` /
/// `--numstat` / `--summary` and none of the flags that apply the patch anyway.
fn git_apply_is_check_only(tail: &[&Word]) -> bool {
    let mut check = false;
    for w in tail {
        if w.expansion.is_some() || w.glob {
            return false;
        }
        let t = word_text(w);
        match t.as_str() {
            "--check" | "--stat" | "--numstat" | "--summary" => check = true,
            "--apply" | "--index" | "--cached" | "--3way" | "-3" | "--reject" | "-N"
            | "--intent-to-add" => return false,
            _ => {}
        }
    }
    check
}

/// `git` under an unknown cwd: the subcommands that rewrite or delete cwd entries without
/// naming them are `Opaque`; add / commit / merge / status / log / ... are `NoPath` (add and
/// commit only touch the index and object store, R36-2), as are `clean` listing only and
/// `apply` checking only.
fn git_unk_verb(args: &[&Word]) -> UnkVerb {
    let (sub, tail) = match git_sub(args) {
        GitSub::Bare => return UnkVerb::NoPath,
        GitSub::Unparsed => return UnkVerb::Opaque,
        GitSub::Sub(s, t) => (s, t),
    };
    let flag = |f: &[&str]| {
        tail.iter()
            .any(|w| w.expansion.is_some() || w.glob || f.contains(&word_text(w).as_str()))
    };
    let first_tail = tail.first().map(|w| word_text(w));
    match sub.as_str() {
        "clean" if git_clean_is_dry_run(tail) => UnkVerb::NoPath,
        "apply" if git_apply_is_check_only(tail) => UnkVerb::NoPath,
        "clean" | "rm" | "mv" | "checkout" | "restore" | "apply" => UnkVerb::Opaque,
        "reset" if flag(&["--hard", "--merge", "--keep"]) => UnkVerb::Opaque,
        "stash" if !matches!(first_tail.as_deref(), Some("list" | "show")) => UnkVerb::Opaque,
        _ => UnkVerb::NoPath,
    }
}

/// Whether `w` is the target of a file-descriptor duplicate / close redirect (`>&2`, `2>&1`,
/// `>&-`, `2>&-`, `<&0`): not a path (R36-1). `>&file` (a non-digit word) makes bash write the
/// file, so it is not one.
pub(super) fn is_fd_target(w: &Word) -> bool {
    if !w.dup || w.expansion.is_some() || w.glob {
        return false;
    }
    let t = word_text(w);
    let d = t.strip_suffix('-').unwrap_or(&t);
    t == "-" || (!d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
}

/// The wrapped command of `env` / `command` / `builtin` / `exec` / `nohup` / `stdbuf` /
/// `timeout` / `nice` / `time` (`args` = the words after the wrapper), for the unknown-cwd
/// classification (R36-2). `None` for any option or operand shape not listed (`env -C`,
/// `env -S`, `sudo`, `ionice`...): the caller then treats the command as write-capable.
fn unk_peel<'a>(name: &str, args: &'a [&'a Word]) -> Option<(&'a Word, &'a [&'a Word])> {
    let lit = |w: &Word| (w.expansion.is_none() && !w.glob).then(|| word_text(w));
    let cmd_at = |i: usize| -> Option<(&'a Word, &'a [&'a Word])> {
        let w = *args.get(i)?;
        if w.glob {
            return None;
        }
        Some((w, &args[i + 1..]))
    };
    let mut i = 0;
    match name {
        "timeout" | "nice" | "time" => return peel_wrapper(name, args),
        "builtin" | "nohup" => {}
        "command" => {
            while args
                .get(i)
                .and_then(|w| lit(w))
                .is_some_and(|t| t == "-p" || t == "--")
            {
                i += 1;
            }
        }
        "exec" => loop {
            match args.get(i).and_then(|w| lit(w)).as_deref() {
                Some("-c" | "-l" | "--") => i += 1,
                Some("-a") => i += 2,
                _ => break,
            }
        },
        "env" => loop {
            let w = *args.get(i)?;
            if is_assign_shape(w) {
                i += 1;
                continue;
            }
            match lit(w).as_deref() {
                Some("--" | "-i" | "-" | "--ignore-environment" | "-v") => i += 1,
                Some("-u") => i += 2,
                Some(t) if t.starts_with("--unset=") => i += 1,
                Some(t) if t.starts_with("-u") && !t.starts_with("--") => i += 1,
                Some(t) if t.starts_with('-') => return None,
                _ => break,
            }
        },
        "stdbuf" => loop {
            match args.get(i).and_then(|w| lit(w)).as_deref() {
                Some("-i" | "-o" | "-e" | "--input" | "--output" | "--error") => i += 2,
                Some(t)
                    if t.starts_with("--input=")
                        || t.starts_with("--output=")
                        || t.starts_with("--error=") =>
                {
                    i += 1
                }
                Some(t)
                    if t.len() > 2
                        && !t.starts_with("--")
                        && matches!(&t[..2], "-i" | "-o" | "-e") =>
                {
                    i += 1
                }
                Some(t) if t.starts_with('-') => return None,
                _ => break,
            }
        },
        _ => return None,
    }
    // The wrapped command word must not itself be an option (`nohup --help`, `builtin -x`).
    if args
        .get(i)
        .and_then(|w| lit(w))
        .is_some_and(|t| t.starts_with('-'))
    {
        return None;
    }
    cmd_at(i)
}

/// Whether the expansion word `w` expands to ONE word (R37-1): the word is exactly a lone
/// `$NAME` / `${NAME}`, or no `$` / backtick / `{` of it is outside double quotes (`"$X"`,
/// `"$(cmd)"`). An unquoted command substitution, backtick, brace or concatenation (`$A$B`)
/// word-splits, so its value can carry extra words (`--target-dir S`): it is not a value.
fn non_splitting(w: &Word) -> bool {
    is_lone_var(w)
        || !w
            .chars
            .iter()
            .any(|&(c, q)| !q && matches!(c, '$' | '`' | '{'))
}

fn is_lone_var(w: &Word) -> bool {
    if w.chars.iter().any(|&(_, q)| q) {
        return false;
    }
    let t = word_text(w);
    let name = match t.strip_prefix('$') {
        Some(r) => match r.strip_prefix('{') {
            Some(b) => b.strip_suffix('}'),
            None => Some(r),
        },
        None => None,
    };
    name.is_some_and(|n| {
        n.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Words that hold a value, not a path, in a segment that may run in an unknown directory
/// (R36-2): the expansions among the arguments of `git add` / `git commit` (they touch only the
/// index and object store: `git commit -m "$MSG"`, `git add $FILES`) and the value of cargo's
/// `-p` / `--package` (`cargo test -p $c`). Only for a command whose unknown-cwd verb is
/// [`UnkVerb::NoPath`]. The caller judges these words as read-only.
pub(super) fn unknown_value_words(
    words: &[Word],
    sets: &std::collections::BTreeMap<usize, CwdSet>,
) -> std::collections::HashSet<usize> {
    let mut by_seg: std::collections::BTreeMap<usize, Vec<(usize, &Word)>> = Default::default();
    for (i, w) in words
        .iter()
        .enumerate()
        .filter(|(_, w)| w.redir == Redir::None)
    {
        by_seg.entry(w.seg).or_default().push((i, w));
    }
    let mut out = std::collections::HashSet::new();
    for (seg, ws) in by_seg {
        if !sets.get(&seg).is_some_and(|s| s.contains(&Cwd::Unknown)) {
            continue;
        }
        let plain: Vec<&Word> = ws.iter().map(|&(_, w)| w).collect();
        let Some(ci) = plain.iter().position(|w| {
            !(w.expansion.is_none()
                && (is_assign_shape(w) || KEYWORDS.contains(&word_text(w).as_str())))
        }) else {
            continue;
        };
        let (mut cmd, mut rest) = (plain[ci], &plain[ci + 1..]);
        let mut peeled = true;
        while peeled {
            peeled = false;
            let lit = word_text(cmd);
            let name = lit.rsplit('/').next().unwrap_or("");
            if cmd.expansion.is_none() && WRAPPERS.contains(&name) {
                match unk_peel(name, rest) {
                    Some((c, r)) => {
                        (cmd, rest) = (c, r);
                        peeled = true;
                    }
                    None => break,
                }
            }
        }
        if cmd.expansion.is_some() || unk_verb(cmd, rest, false) != UnkVerb::NoPath {
            continue;
        }
        let lit = word_text(cmd);
        let value_words: Vec<&Word> = match lit.rsplit('/').next().unwrap_or("") {
            "git" => match git_sub(rest) {
                GitSub::Sub(sub, tail) if sub == "add" || sub == "commit" => tail
                    .iter()
                    .copied()
                    .filter(|w| w.expansion.is_some() && non_splitting(w))
                    .collect(),
                _ => continue,
            },
            "cargo" => rest
                .windows(2)
                .filter(|p| {
                    p[0].expansion.is_none()
                        && matches!(word_text(p[0]).as_str(), "-p" | "--package")
                        && p[1].expansion.is_some()
                        && non_splitting(p[1])
                })
                .map(|p| p[1])
                .collect(),
            _ => continue,
        };
        for v in value_words {
            if let Some(&(i, _)) = ws.iter().find(|&&(_, x)| std::ptr::eq(x, v)) {
                out.insert(i);
            }
        }
    }
    out
}

/// The relative words of each segment again under every other possible directory of that
/// segment; under an unknown directory only a redirect-out target, a relative operand of a
/// delete / write / move verb ([`UnkVerb::Operands`]) or a worktree-rewriting git subcommand
/// ([`UnkVerb::Opaque`]) is denied.
pub(super) fn cwd_variant_words(
    words: &[Word],
    writes: &std::collections::HashMap<usize, bool>,
    sets: &std::collections::BTreeMap<usize, CwdSet>,
    home: Option<&str>,
    out: &mut Vec<WordPath>,
) {
    let unk = segment_unk_verbs(words);
    let value_words = unknown_value_words(words, sets);
    let mut cmd_word: std::collections::HashMap<usize, usize> = Default::default();
    for (i, w) in words.iter().enumerate() {
        if is_command_word(w) {
            cmd_word.entry(w.seg).or_insert(i);
        }
    }
    // Non-option operands after the command word (an option is a literal word starting with
    // `-` before a literal `--`).
    let mut operand = vec![false; words.len()];
    let mut past_dd: std::collections::HashSet<usize> = Default::default();
    for (i, w) in words.iter().enumerate() {
        if w.redir != Redir::None || cmd_word.get(&w.seg).is_none_or(|&c| i <= c) {
            continue;
        }
        let t: String = w.chars.iter().map(|&(c, _)| c).collect();
        let literal = w.expansion.is_none() && !w.glob;
        if literal && !past_dd.contains(&w.seg) && t == "--" {
            past_dd.insert(w.seg);
        } else {
            operand[i] = !literal || past_dd.contains(&w.seg) || !t.starts_with('-');
        }
    }
    for (i, w) in words.iter().enumerate() {
        let Some(set) = sets.get(&w.seg) else {
            continue;
        };
        if w.glob && w.expansion.is_none() {
            continue; // a glob next to a `cd` is already a CwdGlob deny
        }
        let write = match w.redir {
            Redir::Out => true,
            Redir::In => false,
            Redir::None => writes.get(&w.seg).copied().unwrap_or(true) && !value_words.contains(&i),
        };
        let is_cmd = cmd_word.get(&w.seg) == Some(&i);
        let base = plain_word_paths(w, write, home);
        for c in set {
            match c {
                Cwd::Rel(p) if p.is_empty() => {}
                Cwd::Rel(_) if is_cmd => {}
                Cwd::Rel(p) => out.extend(base.iter().filter_map(|wp| path_under(p, wp))),
                Cwd::Unknown => {
                    let leads_abs = matches!(w.chars.first(), Some(&('/', _)))
                        || w.chars.first() == Some(&('~', false));
                    let verb = unk.get(&w.seg).copied().unwrap_or(UnkVerb::NoPath);
                    if is_cmd && verb == UnkVerb::Opaque {
                        out.push(opaque_deny(format!(
                            "the Bash command `{}` rewrites or deletes files in the current \
                             directory after a `cd` whose target the fde gate cannot compute",
                            w.spelled
                        )));
                    }
                    let hit = match w.redir {
                        Redir::Out => !is_fd_target(w),
                        Redir::In => false,
                        Redir::None => verb == UnkVerb::Operands && operand[i],
                    };
                    if hit && !is_cmd && !leads_abs {
                        out.push(WordPath::Unresolvable {
                            why: format!(
                                "the Bash word `{}` is a relative path written after a `cd` \
                                 whose target the fde gate cannot compute, so it cannot tell \
                                 which directory it is in",
                                w.spelled
                            ),
                            kind: Unres::Other,
                            prefixes: vec![String::new()],
                            write: true,
                        });
                    }
                }
            }
        }
    }
}

/// R33-2: `PATH` assigned a value with a relative entry (`.`, empty, `./x`, `$x`) makes every
/// later bare command word run whatever a planted file of that name says.
pub(super) fn relative_path_entry(words: &[Word]) -> Option<String> {
    for w in words {
        let t = word_text(w);
        let Some(v) = t.strip_prefix("PATH+=").or_else(|| t.strip_prefix("PATH=")) else {
            continue;
        };
        let bad = v.split(':').any(|e| {
            !(e.starts_with('/')
                || e.starts_with("~/")
                || var_slash_prefix(e)
                || e == "$PATH"
                || e == "${PATH}")
        });
        if bad {
            return Some(t);
        }
    }
    None
}

/// `$NAME/...` or `${NAME}/...` (NAME a shell identifier): a PATH entry led by a variable
/// whose runtime value is normally absolute (PWD, HOME, VIRTUAL_ENV, CARGO_HOME ...). A bare
/// `$NAME` with no `/`, an empty entry, `.`, `./x` and `x/y` are still relative.
fn var_slash_prefix(e: &str) -> bool {
    let Some(r) = e.strip_prefix('$') else {
        return false;
    };
    let (name, after) = match r.strip_prefix('{') {
        Some(b) => match b.split_once('}') {
            Some(p) => p,
            None => return false,
        },
        None => {
            let n = r
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(r.len());
            r.split_at(n)
        }
    };
    let mut nc = name.chars();
    nc.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && nc.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && after.starts_with('/')
}
