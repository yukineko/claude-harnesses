//! The git working-tree-discard verdict for a linked worktree checkout that
//! does not contain the session cwd (user ruling 2026-11-20, backlog
//! 606a93ab). Split out of `detect/git.rs`; [`super::managed_worktree_git`]
//! classifies the checkout, the discard arms there consult
//! [`managed_discard`].

use super::{Ctx, Determination, Probe};
use crate::facts::git::{seen_class as sc, Seen};

/// Which linked worktree checkout, if any, a git working-tree-discard runs in
/// (see [`super::managed_worktree_git`]).
pub(super) enum ManagedWt {
    /// Not a managed linked worktree checkout (or not shown to be one): the
    /// caller keeps the exact verdict it had before the 2026-11-07 ruling.
    No,
    /// A linked checkout whose effective work tree is NOT observed to be that
    /// checkout: `core.worktree` is set (or its config could not be read, or
    /// it `include`s another file) in its config files; `core.bare` is not
    /// read, so git would discard in another tree (backlog
    /// 9c16942b; user ruling 2026-11-30). A working-tree discard is Deny.
    Redirected,
    /// The linked checkout that contains the session cwd
    /// ([`crate::scope::SafeRoots::session_cwd`]): the session's OWN worktree.
    Own,
    /// A linked checkout that does NOT contain the session cwd (or there is no
    /// session cwd, or the checkout could not be resolved): another session's
    /// worktree. Holds the directory git discovers the checkout from.
    Other(String),
}

/// The managed-checkout verdict for one working-tree-discard form (`what`
/// names it in the Ask reason): `None` — not a managed checkout, the caller
/// keeps its own verdict; `Some(Allow)` — the session's own checkout, or
/// another session's checkout that [`linked_checkout_is_clean`] positively
/// reports clean (`include_ignored`: ignored files count as changes, for
/// `git clean -x`/`-X`); `Some(Ask)` — another session's checkout with
/// uncommitted changes, or one whose cleanliness cannot be observed (user
/// ruling 2026-11-20, backlog 606a93ab; a subagent's Ask is hardened to Deny).
pub(super) fn managed_discard(
    managed: &ManagedWt,
    what: &str,
    include_ignored: bool,
) -> Option<Probe> {
    match managed {
        ManagedWt::No => None,
        ManagedWt::Redirected => Some(redirected_deny(what)),
        ManagedWt::Own => Some(Probe::Allow),
        ManagedWt::Other(dir) => Some(other_worktree_discard(dir, what, include_ignored)),
    }
}

/// The Deny for a discard in a [`ManagedWt::Redirected`] checkout (only
/// `core.worktree`, an unreadable config or an `include` leads here; see
/// [`work_tree_redirected`]; `core.bare` is not read).
pub(super) fn redirected_deny(what: &str) -> Probe {
    Probe::seen(Seen::new(sc::REDIRECTED_WORKTREE).what(what))
}

/// Is the work tree git uses from the linked checkout `dir` NOT observed to
/// be `dir` itself? `Known(false)` only when `dir/.git` is a `gitdir:` file
/// and none of the config files git reads for that worktree (`<gitdir>/config`,
/// `<gitdir>/config.worktree`, `<common>/config`, `<common>/config.worktree`)
/// sets `core.worktree` and none of them `include`s
/// another file. A missing config file is "not set"; any other read failure,
/// an unparseable pointer or an include is `Known(true)` / `Undetermined`
/// (both are read as redirected by the caller).
pub(super) fn work_tree_redirected(dir: &str) -> Determination<bool> {
    let dotgit = format!("{}/.git", dir.trim_end_matches('/'));
    let pointer = match harness_core::boundary::read_to_string(std::path::Path::new(&dotgit)) {
        Determination::Known(Some(s)) => s,
        Determination::Known(None) => {
            return Determination::undetermined(format!("{dotgit} does not exist"))
        }
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    let Some(target) = pointer
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return Determination::undetermined(format!("{dotgit} has no gitdir: pointer"));
    };
    let gitdir = if target.starts_with('/') {
        std::path::PathBuf::from(target)
    } else {
        std::path::Path::new(dir).join(target)
    };
    let mut files = vec![gitdir.join("config"), gitdir.join("config.worktree")];
    match harness_core::boundary::read_to_string(&gitdir.join("commondir")) {
        Determination::Known(Some(c)) => {
            let common = gitdir.join(c.trim());
            files.push(common.join("config"));
            files.push(common.join("config.worktree"));
        }
        Determination::Known(None) => {}
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    for f in &files {
        match harness_core::boundary::read_to_string(f) {
            Determination::Known(Some(text)) => {
                if config_redirects_work_tree(&text) {
                    return Determination::known(true);
                }
            }
            Determination::Known(None) => {}
            Determination::Undetermined(u) => return Determination::Undetermined(u),
        }
    }
    Determination::known(false)
}

/// Does git-config `text` set `core.worktree`, or include another file (whose
/// content is not read, so not shown clean)?
fn config_redirects_work_tree(text: &str) -> bool {
    let mut in_core = false;
    for raw in text.lines() {
        let mut line = raw.trim();
        if let Some(h) = line.strip_prefix('[') {
            let (name, rest) = h.split_once(']').unwrap_or((h, ""));
            let section = name.split_whitespace().next().unwrap_or("");
            if section.eq_ignore_ascii_case("include") || section.eq_ignore_ascii_case("includeif")
            {
                return true;
            }
            in_core = name.trim().eq_ignore_ascii_case("core");
            line = rest.trim();
        }
        if !in_core || line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        // `core.bare` is not read: a bare common repository with linked
        // worktrees (`bare = true` in the common config) is a normal layout
        // in which each linked checkout keeps its own work tree.
        let key = line.split_once('=').map_or(line, |(k, _)| k);
        if key.trim().eq_ignore_ascii_case("worktree") {
            return true;
        }
    }
    false
}

/// [`managed_discard`] for [`ManagedWt::Other`]: Allow only on a positive
/// clean report, Ask for reported changes and for every probe failure.
pub(super) fn other_worktree_discard(dir: &str, what: &str, include_ignored: bool) -> Probe {
    match linked_checkout_is_clean(dir, include_ignored) {
        Determination::Known(true) => Probe::Allow,
        Determination::Known(false) => {
            Probe::seen(Seen::new(sc::OTHER_WORKTREE_DIRTY).what(what).dir(dir))
        }
        Determination::Undetermined(u) => Probe::seen(
            Seen::new(sc::OTHER_WORKTREE_UNDETERMINED)
                .what(what)
                .dir(dir)
                .why(u.reason().to_string()),
        ),
    }
}

/// One bounded git probe in `dir`: Known(stdout) only on exit 0.
fn git_probe(dir: &str, args: &[&str]) -> Determination<String> {
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd).arg("-C").arg(dir);
    // Stricter stat refresh than the repo may configure (review R85-1): a
    // weakened `core.trustctime` / `core.checkStat` can hide a same-size edit
    // with a restored mtime. Shared by every probe; the flags can only make a
    // tree look dirtier. `status` may refresh the index (as `git status` does).
    cmd.args([
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.trustctime=true",
        "-c",
        "core.checkStat=default",
    ]);
    cmd.args(args);
    match harness_core::boundary::run_with_timeout(&mut cmd, std::time::Duration::from_millis(3000))
    {
        Determination::Known(out) => out.stdout_allowing(&[0]),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// `git config [--bool] --get <key>` in `dir`: `Known(None)` when unset (exit 1,
/// empty output), `Known(Some(trimmed value))` on exit 0, anything else
/// (invalid value, spawn failure, timeout, other exit) `Undetermined`.
fn config_value(dir: &str, key: &str, as_bool: bool) -> Determination<Option<String>> {
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd).arg("-C").arg(dir);
    cmd.args(["--no-optional-locks", "config"]);
    if as_bool {
        cmd.arg("--bool");
    }
    cmd.args(["--get", key]);
    match harness_core::boundary::run_with_timeout(&mut cmd, std::time::Duration::from_millis(3000))
    {
        Determination::Known(out) => {
            let code = out.code();
            match out.stdout_allowing(&[0, 1]) {
                Determination::Known(s) if code == 0 => {
                    Determination::known(Some(s.trim().to_string()))
                }
                Determination::Known(s) if s.trim().is_empty() => Determination::known(None),
                Determination::Known(_) => {
                    Determination::undetermined(format!("git config {key} exited 1 with output"))
                }
                Determination::Undetermined(u) => Determination::Undetermined(u),
            }
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Is the stat check weakened so a same-size edit with a restored mtime could
/// stay invisible to `git status` (review R85-1)? `Known(true)` when
/// `core.trustctime` is set and not true, `core.checkStat` is set and not
/// `default`, or `core.ignoreStat` is true; unset keys are fine. A probe
/// failure or an unparseable value is `Undetermined` (the caller denies).
fn stat_check_weakened(dir: &str) -> Determination<bool> {
    match config_value(dir, "core.trustctime", true) {
        Determination::Known(None) => {}
        Determination::Known(Some(v)) if v == "true" => {}
        Determination::Known(Some(_)) => return Determination::known(true),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    match config_value(dir, "core.checkStat", false) {
        Determination::Known(None) => {}
        Determination::Known(Some(v)) if v.eq_ignore_ascii_case("default") => {}
        Determination::Known(Some(_)) => return Determination::known(true),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    match config_value(dir, "core.ignoreStat", true) {
        Determination::Known(None) => {}
        Determination::Known(Some(v)) if v == "false" => {}
        Determination::Known(Some(_)) => return Determination::known(true),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    Determination::known(false)
}

/// Is any `filter.*` git config key visible to the repo at `dir` (any scope:
/// system, global, local, worktree, `include`d)? `git config --get-regexp
/// '^filter\.'` exit 0 is `Known(true)`; exit 1 with empty output is
/// `Known(false)`; any other exit, output on exit 1, or probe failure is
/// `Undetermined` (review R84-1).
fn any_filter_driver_configured(dir: &str) -> Determination<bool> {
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd).arg("-C").arg(dir);
    cmd.args([
        "--no-optional-locks",
        "config",
        "--get-regexp",
        "^filter\\.",
    ]);
    match harness_core::boundary::run_with_timeout(&mut cmd, std::time::Duration::from_millis(3000))
    {
        Determination::Known(out) => {
            let code = out.code();
            match out.stdout_allowing(&[0, 1]) {
                Determination::Known(_) if code == 0 => Determination::known(true),
                Determination::Known(s) if s.trim().is_empty() => Determination::known(false),
                Determination::Known(_) => Determination::undetermined(
                    "git config filter probe exited 1 with output".to_string(),
                ),
                Determination::Undetermined(u) => Determination::Undetermined(u),
            }
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Is the commit `HEAD` of the checkout at `dir` kept alive by some ref other
/// than `HEAD` and the currently checked-out branch? `Known(true)` ONLY when
/// `git rev-parse --symbolic-full-name HEAD` and `git for-each-ref --contains
/// HEAD` over refs/heads, refs/remotes and refs/tags both exit 0 and at least
/// one listed ref is neither the current branch nor a symbolic ref (a
/// `refs/remotes/*/HEAD` symref may resolve to the current branch itself, so a
/// symref never counts). Any probe failure is `Undetermined`; no such ref is
/// `Known(false)`; the caller keeps its Deny for both.
pub(super) fn head_kept_by_other_ref(dir: &str) -> Determination<bool> {
    let current = match git_probe(dir, &["rev-parse", "--symbolic-full-name", "HEAD"]) {
        Determination::Known(s) => s.trim().to_string(),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    if current.is_empty() {
        return Determination::undetermined("empty output from rev-parse HEAD".to_string());
    }
    let listing = match git_probe(
        dir,
        &[
            "for-each-ref",
            "--contains",
            "HEAD",
            "--format=%(refname)%09%(symref)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
    ) {
        Determination::Known(s) => s,
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    let kept = listing.lines().any(|l| match l.split_once('\t') {
        Some((name, symref)) => symref.is_empty() && !name.is_empty() && name != current,
        None => false,
    });
    Determination::known(kept)
}

/// Does the git checkout at `dir` hold nothing a working-tree discard could
/// destroy? `Known(true)` ONLY when `git status --porcelain=v1 -z
/// --untracked-files=all --ignore-submodules=none` (plus `--ignored` when
/// `include_ignored`) exits 0 with empty output AND `git ls-files -v -z` exits
/// 0 with every index entry tagged `H` (no assume-unchanged / skip-worktree
/// entry, whose local edits status would not show). Any status output or
/// non-`H` tag is `Known(false)`; spawn failure, timeout, signal or any other
/// exit is `Undetermined`.
pub(super) fn linked_checkout_is_clean(dir: &str, include_ignored: bool) -> Determination<bool> {
    let probe = |args: &[&str]| git_probe(dir, args);
    // `--ignore-submodules=none` overrides `submodule.<name>.ignore` /
    // `diff.ignoreSubmodules` config that would otherwise hide dirty
    // submodule content from the status probe.
    let mut status = vec![
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ];
    if include_ignored {
        status.push("--ignored");
    }
    match probe(&status) {
        Determination::Known(s) if s.is_empty() => {}
        Determination::Known(_) => return Determination::known(false),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    // Index entries marked assume-unchanged (lowercase tag) or skip-worktree
    // (`S`) can carry local edits that `git status` does not show. Every
    // entry must carry the plain `H` tag; anything else is not clean.
    match probe(&["ls-files", "-v", "-z"]) {
        Determination::Known(s) => Determination::known(
            s.split('\0')
                .filter(|r| !r.is_empty())
                .all(|r| r.starts_with("H ")),
        ),
        Determination::Undetermined(u) => Determination::Undetermined(u),
    }
}

/// `git reset --hard <ref>` in a PRIMARY working tree (its `.git` is a
/// directory) loses nothing when the tree is clean and its HEAD commit is also
/// reachable from another ref. True ONLY when: the line is one plain git
/// command; the words after `reset` are exactly `--hard` and one ordinary
/// (non-option, not the literal `HEAD`, which stays Deny as the 9352d929 suite
/// pins for a primary tree) target; the only global option is at most one `-C <dir>`;
/// `<dir>/.git` is observed to be a directory; the shared clean probe
/// ([`linked_checkout_is_clean`], same untracked-file policy as the linked
/// worktree case) reports `Known(true)`; [`head_kept_by_other_ref`] reports
/// `Known(true)`; and the target tracks no path that is ignored or untracked
/// in this tree (the clean probe ignores ignored files, which a reset to a
/// ref tracking them would overwrite; review R80B-1). Any probe failure or ambiguity is false and the caller keeps
/// its Deny.
pub(super) fn reset_hard_in_clean_primary_tree_head_kept(
    ctx: &Ctx<'_>,
    rest: &[&str],
    idx: usize,
) -> bool {
    if ctx.git_eligible_rest.as_deref() != Some(rest.join(" ").as_str()) {
        return false;
    }
    let ops = &rest[idx + 1..];
    let targets: Vec<&&str> = ops.iter().filter(|o| **o != "--hard").collect();
    if ops.len() != 2
        || targets.len() != 1
        || targets[0].is_empty()
        || *targets[0] == "HEAD"
        || targets[0].starts_with('-')
    {
        return false;
    }
    let Some(dir) = plain_git_dir(ctx, rest, idx) else {
        return false;
    };
    primary_tree_reset_is_safe(&dir, targets[0])
}

/// The tree-state half of [`reset_hard_in_clean_primary_tree_head_kept`]:
/// `<dir>/.git` is observed to be a directory, the tree is positively clean,
/// HEAD is kept by another ref, and the reset `target` tracks no path that is
/// ignored or untracked in this tree (review R80B-1: the clean probe does not
/// see ignored files, yet `reset --hard` overwrites them when the target
/// tracks them). Shared with the mission filter, which re-imposes the
/// main-checkout Deny on the command words and must give it up under exactly
/// this condition.
pub(crate) fn primary_tree_reset_is_safe(dir: &str, target: &str) -> bool {
    match std::fs::symlink_metadata(std::path::Path::new(dir).join(".git")) {
        Ok(m) if m.file_type().is_dir() => {}
        Ok(_) | Err(_) => return false,
    }
    matches!(
        linked_checkout_is_clean(dir, false),
        Determination::Known(true)
    ) && matches!(head_kept_by_other_ref(dir), Determination::Known(true))
        && matches!(
            target_clobbers_local_paths(dir, target),
            Determination::Known(false)
        )
}

/// Does the tree of `rev` contain a gitlink, a `.gitmodules`, or a
/// `.gitattributes` (any directory) mentioning `filter`? Any probe failure or
/// unreadable blob is `Undetermined`.
fn tree_has_submodule_or_filter(dir: &str, rev: &str) -> Determination<bool> {
    let listing = match git_probe(dir, &["ls-tree", "-r", "-z", "--full-tree", rev]) {
        Determination::Known(s) => s,
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    for entry in listing.split('\0').filter(|e| !e.is_empty()) {
        let Some((meta, path)) = entry.split_once('\t') else {
            return Determination::undetermined("unparseable ls-tree entry".to_string());
        };
        if meta.split(' ').next() == Some("160000") {
            return Determination::known(true);
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.eq_ignore_ascii_case(".gitmodules") {
            return Determination::known(true);
        }
        if name.eq_ignore_ascii_case(".gitattributes") {
            let spec = format!("{rev}:{path}");
            match git_probe(dir, &["cat-file", "blob", &spec]) {
                Determination::Known(s) => {
                    if s.to_ascii_lowercase().contains("filter") {
                        return Determination::known(true);
                    }
                }
                Determination::Undetermined(u) => return Determination::Undetermined(u),
            }
        }
    }
    Determination::known(false)
}

/// `.git/info/attributes` (local, in no tree): absent is `Known(false)`; an
/// unreadable one or an unresolvable path is `Undetermined`.
fn local_info_attributes_mention_filter(dir: &str) -> Determination<bool> {
    let path = match git_probe(
        dir,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/attributes",
        ],
    ) {
        Determination::Known(s) => s.trim().to_string(),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    if path.is_empty() {
        return Determination::undetermined("empty info/attributes path".to_string());
    }
    match std::fs::read(&path) {
        Ok(b) => Determination::known(
            String::from_utf8_lossy(&b)
                .to_ascii_lowercase()
                .contains("filter"),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::known(false),
        Err(e) => Determination::undetermined(format!("cannot read info/attributes: {e}")),
    }
}

/// Would `git reset --hard <target>` overwrite a path that is ignored or
/// untracked here? `Known(false)` ONLY when the target resolves to a commit,
/// every probe exits 0, and no path tracked by the target equals, lies under,
/// or is a parent of an ignored/untracked entry (directory entries are
/// collapsed by `--directory`, hence the prefix match both ways). Paths are
/// compared after ASCII lowercasing ALWAYS, regardless of `core.ignorecase`:
/// on a case-insensitive filesystem `Secret.env` and `secret.env` are one file
/// (review R81-1), and a false deny is acceptable. If ANY tracked path or ANY
/// local ignored/untracked entry contains a non-ASCII byte the result is
/// `Known(true)` (clobber, deny), because Unicode case folding and NFC/NFD
/// normalization cannot be done soundly here (review R82-1); the probes use
/// `-z`, so git does not quote such names. A path that is not valid UTF-8
/// makes the probe output undeterminable, hence deny. Any probe failure or an unresolvable target is
/// `Undetermined`, which the caller treats as deny. Also `Known(true)` (deny)
/// when HEAD's tree or the target's tree has a gitlink (mode 160000) or a
/// `.gitmodules` path (`submodule.recurse` makes reset recurse into it), or when
/// any `.gitattributes` in either tree, or `.git/info/attributes`, mentions the
/// token `filter` (clean/smudge filters rewrite what reset writes) (review R83-1),
/// or when any `filter.*` config key exists in any scope (review R84-1), or when
/// a weakened stat check is configured (`core.trustctime` not true,
/// `core.checkStat` not default, `core.ignoreStat` true; review R85-1; the
/// clean probe additionally forces the strict settings via `-c`). The
/// `.gitattributes` / `.gitmodules` basenames match ASCII-case-insensitively
/// (review R84-2).
fn target_clobbers_local_paths(dir: &str, target: &str) -> Determination<bool> {
    let spec = format!("{target}^{{commit}}");
    let commit = match git_probe(dir, &["rev-parse", "--verify", "--end-of-options", &spec]) {
        Determination::Known(s) => s.trim().to_string(),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    if commit.is_empty() {
        return Determination::undetermined("empty output resolving reset target".to_string());
    }
    for rev in ["HEAD", commit.as_str()] {
        match tree_has_submodule_or_filter(dir, rev) {
            Determination::Known(false) => {}
            Determination::Known(true) => return Determination::known(true),
            Determination::Undetermined(u) => return Determination::Undetermined(u),
        }
    }
    match local_info_attributes_mention_filter(dir) {
        Determination::Known(false) => {}
        Determination::Known(true) => return Determination::known(true),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    match any_filter_driver_configured(dir) {
        Determination::Known(false) => {}
        Determination::Known(true) => return Determination::known(true),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    match stat_check_weakened(dir) {
        Determination::Known(false) => {}
        Determination::Known(true) => return Determination::known(true),
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    }
    let tracked = match git_probe(dir, &["ls-tree", "-r", "--name-only", "-z", &commit]) {
        Determination::Known(s) => s,
        Determination::Undetermined(u) => return Determination::Undetermined(u),
    };
    let mut local = Vec::new();
    for extra in [&["--ignored"][..], &[][..]] {
        let mut args = vec![
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--directory",
        ];
        args.extend_from_slice(extra);
        match git_probe(dir, &args) {
            Determination::Known(s) => local.push(s),
            Determination::Undetermined(u) => return Determination::Undetermined(u),
        }
    }
    // Non-ASCII anywhere: no sound case/normalization fold is available, deny.
    // `-z` output is never quoted, so these are the real bytes.
    if !tracked.is_ascii() || local.iter().any(|s| !s.is_ascii()) {
        return Determination::known(true);
    }
    let entries: Vec<String> = local
        .iter()
        .flat_map(|s| s.split('\0'))
        .map(|e| e.trim_end_matches('/'))
        .filter(|e| !e.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let clash = tracked
        .split('\0')
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
        .any(|t| {
            entries.iter().any(|e| {
                t == *e
                    || t.strip_prefix(e.as_str())
                        .is_some_and(|r| r.starts_with('/'))
                    || e.strip_prefix(t.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            })
        });
    Determination::known(clash)
}

/// The directory git runs in for a command whose only global option is at
/// most one `-C <dir>`: the placed, `..`-free absolute path, or None.
pub(super) fn plain_git_dir(ctx: &Ctx<'_>, rest: &[&str], idx: usize) -> Option<String> {
    let globals = &rest[..idx];
    let base = ctx.base_for("git");
    let dir = match globals {
        [] => base?.to_string(),
        ["-C", d] => {
            let Determination::Known(d) = ctx.scope.lexical_absolute(d, base) else {
                return None;
            };
            d
        }
        _ => return None,
    };
    if !dir.starts_with('/') || dir.split('/').any(|c| c == "..") {
        return None;
    }
    Some(dir)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn run(dir: &std::path::Path, args: &[&str]) {
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(st.status.success(), "git {args:?}: {st:?}");
    }

    /// An ignored DIRECTORY `build/` collapses to one entry; a target that
    /// tracks `build/x` must still be seen as clobbering it (R80B-1).
    #[test]
    fn target_tracking_file_under_ignored_dir_clobbers() {
        let d = std::env::temp_dir().join(format!("bg_r80b_unit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run(&d, &["init", "-q", "-b", "main"]);
        std::fs::write(d.join(".gitignore"), "build/\n").unwrap();
        run(&d, &["add", ".gitignore"]);
        run(&d, &["commit", "-q", "-m", "base"]);
        run(&d, &["checkout", "-q", "-b", "other"]);
        std::fs::create_dir_all(d.join("build")).unwrap();
        std::fs::write(d.join("build/x"), "t").unwrap();
        run(&d, &["add", "-f", "build/x"]);
        run(&d, &["commit", "-q", "-m", "track"]);
        run(&d, &["checkout", "-q", "main"]);
        std::fs::create_dir_all(d.join("build")).unwrap();
        std::fs::write(d.join("build/x"), "local").unwrap();
        let p = d.to_str().unwrap();
        let clash = target_clobbers_local_paths(p, "other");
        let unresolvable = target_clobbers_local_paths(p, "no-such-ref");
        let _ = std::fs::remove_dir_all(&d);
        assert!(matches!(clash, Determination::Known(true)));
        assert!(matches!(unresolvable, Determination::Undetermined(_)));
    }
}
