//! `git branch` force-delete and `git worktree remove --force`: the two git
//! commands that throw away work git holds nowhere else (memory
//! `worktree-always-merge-then-delete`, backlog 43034f75).
//!
//! gitsub-migrate (2026-12-02): this module is a FACT producer. It reads the
//! repository state (refs, `git status`, the worktree's files) and reports the
//! `unmerged` class word with the observer's wording ([`Adj`]) or nothing;
//! `rules/git.toml` (`git-unmerged`) maps the word to the outcome.
//!
//! * A force-deleted branch (`-D`, or a delete flag plus a force flag in any
//!   spelling: `-d -f`, `-df`, `-fd`, `--delete --force`, `--force --delete`)
//!   loses its commits unless they are reachable from the repository's default
//!   branch. Every operand is checked. Deleting the default branch itself is
//!   reported, including through a spelling the filesystem folds onto it
//!   (`-D Main` / `-D maſter` delete `main` / `master` on APFS): the ref
//!   actually deleted is identified by loose-ref file identity
//!   ([`exact_ref`]), not by string comparison.
//! * Removing a LINKED worktree root is Allow whatever it holds (user ruling
//!   2026-12-08: only that worktree's own checkout is lost). The operand is
//!   judged by [`linked_worktree_root`] (local metadata: a real directory whose
//!   `.git` is a regular file) alone; no status or walk probe is made. An
//!   operand that is not shown to be a linked worktree root (a dir inside
//!   another worktree, a main worktree, a symlink, a missing path) is
//!   reported as `unmerged_undetermined`.
//!
//! The `branch` probes run in the repository git will act on: the cumulative
//! `-C` directory (relative to the segment's base), with `--git-dir` /
//! `--work-tree` forwarded. `worktree remove` runs no git probe now; the
//! cumulative `-C` directory only places a relative operand. Every cannot-determine state is
//! reported, never passed (CLAUDE.md §3): no known working directory (the base is `None`
//! and no absolute `-C`), an unplaceable or unrecognised global option, no
//! operand, an unresolvable default branch, a git probe that exits with a code
//! other than the ones listed for it, fails to spawn, or times out.

use super::git::{adj_class, Adj};
use crate::detect::fileops::positional_operands;
use crate::scope::SafeRoots;
use harness_core::verdict::Determination;

/// Where a relative path of the git command is placed from: the segment's
/// base directory (`None` = not known) and the location model.
pub struct GitBase<'a> {
    pub base: Option<&'a str>,
    pub scope: &'a SafeRoots,
}

/// Per-probe timeout. Several probes run per command; each is a local
/// ref/status read.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// Where the git command acts: the directory it runs in and the repository
/// options that relocate it. All paths are absolute.
struct Target {
    dir: String,
    git_dir: Option<String>,
    work_tree: Option<String>,
}

/// Global options that neither move git nor change which refs it sees.
const INERT_GLOBALS: &[&str] = &[
    "--no-pager",
    "-p",
    "--paginate",
    "-P",
    "--no-replace-objects",
    "--no-optional-locks",
    "--literal-pathspecs",
    "--glob-pathspecs",
    "--noglob-pathspecs",
    "--icase-pathspecs",
    "--no-advice",
];

/// Resolve the repository `globals` (the words before the subcommand) point
/// git at. `-C` applies cumulatively, each relative to the previous (the first
/// relative to `base`); a relative `--git-dir` / `--work-tree` is relative to
/// the final `-C` directory, as git sets them up after changing directory.
/// `-c` / `--config-env` values are skipped (they are not forwarded to the
/// probes). Any other global option is Undetermined.
fn target(loc: &GitBase<'_>, globals: &[&str]) -> Determination<Target> {
    let mut cur: Option<String> = loc.base.map(str::to_string);
    let mut git_dir: Option<&str> = None;
    let mut work_tree: Option<&str> = None;
    let mut i = 0;
    while i < globals.len() {
        let t = globals[i];
        let (key, value) = if matches!(t, "-C" | "--git-dir" | "--work-tree") {
            let Some(v) = globals.get(i + 1) else {
                return Determination::undetermined(format!("git {t} has no value"));
            };
            i += 2;
            (t, *v)
        } else if let Some(v) = t.strip_prefix("--git-dir=") {
            i += 1;
            ("--git-dir", v)
        } else if let Some(v) = t.strip_prefix("--work-tree=") {
            i += 1;
            ("--work-tree", v)
        } else if t == "-c" || t == "--config-env" {
            i += 2;
            continue;
        } else if t.starts_with("--config-env=")
            || (t.starts_with("-c") && t.len() > 2)
            || INERT_GLOBALS.contains(&t)
        {
            i += 1;
            continue;
        } else {
            return Determination::undetermined(format!(
                "git global option `{t}` is not one blastguard can place"
            ));
        };
        match key {
            "-C" => {
                cur = match loc.scope.lexical_absolute(value, cur.as_deref()) {
                    Determination::Known(d) => Some(d),
                    Determination::Undetermined(u) => return Determination::Undetermined(u),
                };
            }
            "--git-dir" => {
                if git_dir.replace(value).is_some() {
                    return Determination::undetermined("git --git-dir given twice");
                }
            }
            _ => {
                if work_tree.replace(value).is_some() {
                    return Determination::undetermined("git --work-tree given twice");
                }
            }
        }
    }
    let Some(dir) = cur else {
        return Determination::undetermined(
            "the directory git runs in is unknown (no known working directory)",
        );
    };
    let place = |p: Option<&str>| -> Determination<Option<String>> {
        match p {
            None => Determination::known(None),
            Some(p) => match loc.scope.lexical_absolute(p, Some(&dir)) {
                Determination::Known(a) => Determination::known(Some(a)),
                Determination::Undetermined(u) => Determination::Undetermined(u),
            },
        }
    };
    let git_dir = match place(git_dir) {
        Determination::Known(g) => g,
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    let work_tree = match place(work_tree) {
        Determination::Known(w) => w,
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    Determination::known(Target {
        dir,
        git_dir,
        work_tree,
    })
}

/// Run `git <args>` against `t` and return its exit code when it is one of
/// `ok_codes` (with stdout); anything else — another code, a spawn failure, a
/// timeout, an unreadable pipe — is Undetermined.
fn probe(t: &Target, args: &[&str], ok_codes: &[i32]) -> Determination<(i32, String)> {
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd).arg("-C").arg(&t.dir);
    if let Some(g) = &t.git_dir {
        cmd.arg(format!("--git-dir={g}"));
    }
    if let Some(w) = &t.work_tree {
        cmd.arg(format!("--work-tree={w}"));
    }
    // fsmonitor would run a configured command; optional locks would write.
    cmd.args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args);
    match harness_core::boundary::run_with_timeout(&mut cmd, PROBE_TIMEOUT) {
        Determination::Known(out) => {
            let code = out.code();
            match out.stdout_allowing(ok_codes) {
                Determination::Known(s) => Determination::known((code, s)),
                Determination::Undetermined(u) => Determination::Undetermined(u),
            }
        }
        Determination::Undetermined(u) => Determination::Undetermined(u),
    }
}

/// `Known(true)` when `full_ref` exists in `t` (exit 0), `Known(false)` when
/// git reports it absent (exit 1); otherwise Undetermined.
fn ref_exists(t: &Target, full_ref: &str) -> Determination<bool> {
    match probe(t, &["rev-parse", "--verify", "--quiet", full_ref], &[0, 1]) {
        Determination::Known((code, _)) => Determination::known(code == 0),
        Determination::Undetermined(u) => Determination::Undetermined(u),
    }
}

/// The repository's default branch: its short name and the existing refs that
/// hold it (the local branch and, when resolved through `origin/HEAD`, the
/// remote-tracking ref).
struct DefaultBranch {
    name: String,
    refs: Vec<String>,
}

/// Pick the default branch of `t`, in this order:
///
/// 1. `refs/remotes/origin/HEAD` as a symbolic ref (`git symbolic-ref`, exit 1
///    = not set, go on) — a recorded fact about the repository;
/// 2. `init.defaultBranch` (`git config --get`, exit 1 = unset), used only when
///    `refs/heads/<it>` exists. This setting only names the initial branch
///    of NEW repositories, so for an existing repo it is a hint, not a fact;
/// 3. a NAME-BASED HEURISTIC, reached only when steps 1 and 2 give nothing:
///    if exactly one of the conventional names `main` / `master` / `trunk`
///    exists as a local branch, it is taken as the default. Nothing in the
///    repository records that it is; a repo whose real default is another
///    branch but which also has e.g. `main` is judged against `main`.
///
/// Undetermined when none of these names an existing ref, when step 3 finds
/// more than one candidate, or when any probe fails. HEAD is never used as the
/// default.
fn default_branch(t: &Target) -> Determination<DefaultBranch> {
    macro_rules! known {
        ($e:expr) => {
            match $e {
                Determination::Known(v) => v,
                Determination::Undetermined(u) => return Determination::Undetermined(u),
            }
        };
    }
    let local = |name: &str| format!("refs/heads/{name}");
    let (code, out) = known!(probe(
        t,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        &[0, 1]
    ));
    if code == 0 {
        let remote = out.trim().to_string();
        let Some(name) = remote.strip_prefix("refs/remotes/origin/") else {
            return Determination::undetermined(format!(
                "refs/remotes/origin/HEAD points outside refs/remotes/origin/: `{remote}`"
            ));
        };
        let name = name.to_string();
        let mut refs = Vec::new();
        for r in [local(&name), remote.clone()] {
            if known!(ref_exists(t, &r)) {
                refs.push(r);
            }
        }
        if refs.is_empty() {
            return Determination::undetermined(format!(
                "refs/remotes/origin/HEAD names `{name}`, but neither {} nor {remote} exists",
                local(&name)
            ));
        }
        return Determination::known(DefaultBranch { name, refs });
    }
    let (code, out) = known!(probe(
        t,
        &["config", "--get", "init.defaultBranch"],
        &[0, 1]
    ));
    if code == 0 {
        let name = out.trim().to_string();
        if !name.is_empty() && known!(ref_exists(t, &local(&name))) {
            let refs = vec![local(&name)];
            return Determination::known(DefaultBranch { name, refs });
        }
    }
    let mut found = Vec::new();
    for name in ["main", "master", "trunk"] {
        if known!(ref_exists(t, &local(name))) {
            found.push(name);
        }
    }
    match found.as_slice() {
        [one] => Determination::known(DefaultBranch {
            name: (*one).to_string(),
            refs: vec![local(one)],
        }),
        [] => Determination::undetermined(
            "no origin/HEAD, no existing init.defaultBranch branch, and none of main/master/trunk \
exists",
        ),
        many => Determination::undetermined(format!(
            "no origin/HEAD or existing init.defaultBranch branch, and more than one candidate \
exists ({})",
            many.join(", ")
        )),
    }
}

/// True for a long option that git's parser accepts as `--<full>`: the full
/// spelling or an unambiguous prefix of at least `min` characters after `--`.
fn long_abbrev(tok: &str, full: &str, min: usize) -> bool {
    tok.strip_prefix("--")
        .is_some_and(|t| t.len() >= min && full.starts_with(t))
}

/// True for a short-option bundle (`-x`, `-xy`) containing `ch`.
fn short_has(tok: &str, ch: char) -> bool {
    tok.len() > 1 && tok.starts_with('-') && !tok.starts_with("--") && tok.contains(ch)
}

/// Options before the `--` that ends them.
fn option_words<'a, 'b>(args: &'b [&'a str]) -> &'b [&'a str] {
    let end = args.iter().position(|t| *t == "--").unwrap_or(args.len());
    &args[..end]
}

/// Operands of `args`: [`positional_operands`] before a `--`, every word after
/// it.
fn operands<'a>(args: &[&'a str]) -> Vec<&'a str> {
    match args.iter().position(|t| *t == "--") {
        Some(p) => {
            let mut v = positional_operands(&args[..p], &[]);
            v.extend(args[p + 1..].iter().copied());
            v
        }
        None => positional_operands(args, &[]),
    }
}

/// An observation that a forced branch/worktree removal may lose work (or that
/// this cannot be determined): reported as the `unmerged` word with the
/// observer's wording; `rules/git.toml` (`git-unmerged`) maps it to the outcome.
fn unmerged(reason: String) -> Option<Adj> {
    Some(Adj::new(adj_class::UNMERGED, reason))
}

/// An observation that blastguard could NOT determine whether the removal loses work
/// (own class, own rule `git-unmerged-undetermined`: unlike a positively observed loss,
/// which the main session may be offered, an undetermined one is never Allow, CLAUDE.md 3).
fn undetermined_loss(reason: String) -> Option<Adj> {
    Some(Adj::new(adj_class::UNMERGED_UNDETERMINED, reason))
}

/// The observation for force-deleting the default branch itself.
fn default_hit(op: &str, name: &str) -> Option<Adj> {
    unmerged(format!(
        "git branch force-delete of `{op}`, which is the repository's default branch \
(`{name}`): deleting it removes the ref every other branch is judged against"
    ))
}

/// The exact ref git acts on for `full`, a ref name `git rev-parse --verify`
/// has just reported as existing.
///
/// * `full` byte-equal to a ref `git for-each-ref <namespace>` lists: `full`.
/// * Otherwise git reached it only through filesystem folding of the loose
///   ref file (APFS folds case AND e.g. `ſ` -> `s`, which no string folding
///   here reproduces). The deleted ref is then identified by FILE IDENTITY:
///   the listed ref whose loose file under `--git-common-dir` has the same
///   (device, inode) as the file `full` opens. Exactly one match: that ref.
/// * No match, more than one, a stat error other than not-found, a probe
///   failure, or a non-unix host: Undetermined.
fn exact_ref(t: &Target, full: &str, namespace: &str) -> Determination<String> {
    macro_rules! known {
        ($e:expr) => {
            match $e {
                Determination::Known(v) => v,
                Determination::Undetermined(u) => return Determination::Undetermined(u),
            }
        };
    }
    let (_, listed) = known!(probe(
        t,
        &["for-each-ref", "--format=%(refname)", namespace],
        &[0]
    ));
    let listed: Vec<&str> = listed.lines().filter(|l| !l.is_empty()).collect();
    if listed.contains(&full) {
        return Determination::known(full.to_string());
    }
    let (_, common) = known!(probe(
        t,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        &[0]
    ));
    let common = std::path::PathBuf::from(common.trim());
    let folded = |why: String| {
        Determination::undetermined(format!(
            "`{full}` matches no existing ref byte-for-byte, so git reaches a ref through \
filesystem case/Unicode folding, and which one could not be established ({why})"
        ))
    };
    let Some(want) = known!(file_id(&common.join(full))) else {
        return folded("its loose ref file is absent".to_string());
    };
    let mut hits = Vec::new();
    for r in listed {
        if known!(file_id(&common.join(r))) == Some(want) {
            hits.push(r);
        }
    }
    match hits.as_slice() {
        [one] => Determination::known((*one).to_string()),
        [] => folded("no listed ref shares its loose ref file".to_string()),
        many => folded(format!("several listed refs share it: {}", many.join(", "))),
    }
}

/// (device, inode) of `p` (not following symlinks); `Known(None)` when it
/// does not exist; Undetermined on any other error or a non-unix host.
fn file_id(p: &std::path::Path) -> Determination<Option<(u64, u64)>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match std::fs::symlink_metadata(p) {
            Ok(m) => Determination::known(Some((m.dev(), m.ino()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::known(None),
            Err(e) => Determination::undetermined(format!("stat {}: {e}", p.display())),
        }
    }
    #[cfg(not(unix))]
    {
        Determination::undetermined(format!(
            "no file identity on this platform for {}",
            p.display()
        ))
    }
}

/// `git <globals> branch <args>`. Nothing is reported unless the command
/// force-deletes; then nothing only when every operand is observed to lose
/// nothing: it names no existing branch, or it is an ancestor of the default
/// branch (and is not the default branch itself). Everything else is reported
/// as the `unmerged` word.
pub fn branch_class(loc: &GitBase<'_>, globals: &[&str], args: &[&str]) -> Option<Adj> {
    let opts = option_words(args);
    // `--d`… is unambiguous for `--delete`; `--force` needs `--for` (`--fo`
    // also matches `--format`).
    let delete = opts
        .iter()
        .any(|t| short_has(t, 'd') || short_has(t, 'D') || long_abbrev(t, "delete", 1));
    let force = opts
        .iter()
        .any(|t| short_has(t, 'f') || short_has(t, 'D') || long_abbrev(t, "force", 3));
    if !(delete && force) {
        return None;
    }
    let remotes = opts
        .iter()
        .any(|t| short_has(t, 'r') || long_abbrev(t, "remotes", 3));
    let observe = |why: String| {
        undetermined_loss(format!(
            "git branch force-delete: blastguard cannot determine that the deleted branch's \
commits are kept elsewhere ({why}), and a force-delete destroys unmerged work"
        ))
    };
    let ops = operands(args);
    if ops.is_empty() {
        return observe("no branch operand to check".to_string());
    }
    let t = match target(loc, globals) {
        Determination::Known(t) => t,
        Determination::Undetermined(u) => return observe(u.reason().as_str().to_string()),
    };
    let default = match default_branch(&t) {
        Determination::Known(d) => d,
        Determination::Undetermined(u) => {
            return observe(format!(
                "the default branch could not be resolved: {}",
                u.reason().as_str()
            ))
        }
    };
    for op in ops {
        let full = if remotes {
            format!("refs/remotes/{op}")
        } else {
            format!("refs/heads/{op}")
        };
        if (!remotes && op == default.name) || default.refs.contains(&full) {
            return default_hit(op, &default.name);
        }
        match ref_exists(&t, &full) {
            Determination::Known(false) => continue, // git deletes nothing for it
            Determination::Known(true) => {}
            Determination::Undetermined(u) => return observe(u.reason().as_str().to_string()),
        }
        // The ref git found may be ANOTHER ref reached through filesystem
        // folding (`-D Main` / `-D maſter` open the loose `main` / `master`
        // file on APFS), so the ref actually deleted is identified by
        // `exact_ref`, not by the spelling.
        let namespace = if remotes {
            "refs/remotes"
        } else {
            "refs/heads"
        };
        let full = match exact_ref(&t, &full, namespace) {
            Determination::Known(r) => r,
            Determination::Undetermined(u) => return observe(u.reason().as_str().to_string()),
        };
        if default.refs.contains(&full) {
            return default_hit(op, &default.name);
        }
        let mut merged = false;
        for d in &default.refs {
            match probe(&t, &["merge-base", "--is-ancestor", &full, d], &[0, 1]) {
                // 0 = `full` is an ancestor of `d`; 1 = it is not.
                Determination::Known((0, _)) => {
                    merged = true;
                    break;
                }
                Determination::Known(_) => {}
                Determination::Undetermined(u) => return observe(u.reason().as_str().to_string()),
            }
        }
        if !merged {
            return unmerged(format!(
                "git branch force-delete of `{op}`: it has commits not reachable from the \
default branch `{}` ({}), so deleting it destroys unmerged work",
                default.name,
                default.refs.join(", ")
            ));
        }
    }
    None
}

/// `git <globals> worktree <args>`. Nothing is reported unless the verb is
/// `remove` with a force flag anywhere in `args` (before or after the verb);
/// then, for every operand, [`linked_worktree_root`] must accept it (checked locally, no
/// git subprocess). When every operand is a linked worktree root the allow-class word
/// `linked_worktree_remove` is reported (user ruling 2026-12-08: removing a linked worktree
/// is Allow whatever it holds, so its contents are no longer probed). A non-root operand, a
/// missing operand or an undetermined target is reported as `unmerged_undetermined`.
/// A relative operand is placed against the directory git runs in
/// (the cumulative `-C` directory, else the segment's base); the globals'
/// repository itself is never probed here.
pub fn worktree_class(loc: &GitBase<'_>, globals: &[&str], args: &[&str]) -> Option<Adj> {
    let opts = option_words(args);
    let verb_pos = args.iter().position(|t| !t.starts_with('-'))?;
    if args[verb_pos] != "remove" {
        return None;
    }
    let force = opts
        .iter()
        .any(|t| short_has(t, 'f') || long_abbrev(t, "force", 1));
    if !force {
        return None;
    }
    let observe = |why: String| {
        undetermined_loss(format!(
            "git worktree remove --force: blastguard cannot determine that the worktree holds \
nothing that would be lost ({why}); a forced removal deletes the whole directory, \
uncommitted, untracked and ignored files included"
        ))
    };
    let ops = operands(&args[verb_pos + 1..]);
    if ops.is_empty() {
        return observe("no worktree operand to check".to_string());
    }
    let t = match target(loc, globals) {
        Determination::Known(t) => t,
        Determination::Undetermined(u) => return observe(u.reason().as_str().to_string()),
    };
    let mut linked = false;
    for op in ops {
        let path = match loc.scope.lexical_absolute(op, Some(&t.dir)) {
            Determination::Known(p) => p,
            Determination::Undetermined(u) => return observe(u.reason().as_str().to_string()),
        };
        // Established locally BEFORE any git subprocess: run with `-C` on a
        // path that is not itself a linked-worktree root, git would walk up
        // and report the ENCLOSING worktree's state (user ruling
        // 2026-11-14: never consult a worktree other than the one named).
        if let Err(why) = linked_worktree_root(std::path::Path::new(&path)) {
            return observe(why);
        }
        // User ruling 2026-12-08: removing a LINKED worktree (established above by local
        // metadata) is Allow whatever it holds - uncommitted, untracked, ignored, nested
        // git, or a stat failure - so no status / walk probe is made. Reported as an
        // allow-class word; `rules/git.toml` (`git-worktree-remove-linked-allow`).
        linked = true;
    }
    linked.then(|| Adj::new(adj_class::LINKED_WORKTREE_REMOVE, String::new()))
}

/// A `.git` FILE alone is not a linked worktree (`git init --separate-git-dir` makes the MAIN
/// worktree's `.git` a file too, `gitdir: <repo>.git`). `Ok(())` only when the `gitdir:` target
/// of `dot_git` (relative to `path`) is a directory whose own `gitdir` file names `dot_git`
/// back, which is how git registers a linked worktree (`<common>/worktrees/<name>/gitdir`).
/// Anything not confirmed (no `gitdir:` line, unreadable, no back-pointer, a different
/// back-pointer) is `Err`, i.e. not linked (verifier round 3).
fn registered_with_git(path: &std::path::Path, dot_git: &std::path::Path) -> Result<(), String> {
    use harness_core::verdict::Determination;
    let not = |why: String| {
        Err(format!(
            "`{}` is not confirmed as a worktree registered with git ({why})",
            path.display()
        ))
    };
    let text = match harness_core::boundary::read_to_string(dot_git) {
        Determination::Known(Some(t)) => t,
        _ => return not("its .git file could not be read".to_string()),
    };
    let Some(line) = text
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:").map(str::trim))
    else {
        return not("its .git file has no `gitdir:` line".to_string());
    };
    let admin = if std::path::Path::new(line).is_absolute() {
        std::path::PathBuf::from(line)
    } else {
        path.join(line)
    };
    let back = match harness_core::boundary::read_to_string(&admin.join("gitdir")) {
        Determination::Known(Some(t)) => t,
        _ => {
            return not(format!(
                "`{}` has no readable `gitdir` back-pointer",
                admin.display()
            ))
        }
    };
    let back = std::path::Path::new(back.trim());
    match (std::fs::canonicalize(back), std::fs::canonicalize(dot_git)) {
        (Ok(a), Ok(b)) if a == b => Ok(()),
        _ => not("the admin dir's `gitdir` does not point back at this .git file".to_string()),
    }
}

/// `Ok(())` only when `path` (absolute, lexically normalised) is, by local
/// metadata alone, the root of a LINKED worktree: `path` itself is a real
/// directory (`symlink_metadata`, not a symlink) and `path/.git` is a regular
/// file (not a symlink, not a directory). A `.git` directory is a main
/// worktree (or a plain repository), which `git worktree remove` never
/// removes; anything else (absent, symlink, unreadable) is `Err`. A `.git` file must also be
/// confirmed by [`registered_with_git`] (its `gitdir:` target has a `gitdir` file pointing
/// back). No git subprocess runs and no parent directory is consulted.
fn linked_worktree_root(path: &std::path::Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "`{}` is not a real directory (a symlink or a file)",
                path.display()
            ))
        }
        Err(e) => return Err(format!("stat {}: {e}", path.display())),
    }
    let dot_git = path.join(".git");
    match std::fs::symlink_metadata(&dot_git) {
        Ok(m) if m.file_type().is_file() => registered_with_git(path, &dot_git),
        Ok(m) if m.file_type().is_dir() => Err(format!(
            "`{}` is a directory, so `{}` is a main worktree or repository, not a linked \
worktree root",
            dot_git.display(),
            path.display()
        )),
        Ok(_) => Err(format!(
            "`{}` is not a regular file, so `{}` is not recognised as a linked worktree root",
            dot_git.display(),
            path.display()
        )),
        Err(e) => Err(format!(
            "`{}` is not recognised as a linked worktree root (stat {}: {e})",
            path.display(),
            dot_git.display()
        )),
    }
}
