//! Protected gate/config path and system-directory classifiers: the call site of
//! the `protected` rule family.
//!
//! Since protected-migrate (2026-12-02) this module holds NO verdict of its own.
//! Each classifier observes a fact about one path (it is a workflow file, a
//! protected gate/config path, a deliberate disarm, a system directory, a
//! symlink that cannot be resolved, ...) and hands it to [`judge`], which builds
//! a [`ProtectedFacts`] record and lets `rules/protected.toml` decide what that
//! fact means (Ask, Deny, system-harm Deny). The reason text is composed here
//! (it names the action and the path) and inserted by the rule as
//! `{protected.detail}`.
//!
//! The wording is shared by every call site (Write, Edit/MultiEdit/
//! NotebookEdit, truncating and append redirects, `cp`/`mv` destination, `tee`,
//! `sed -i`, `sort -o`, `uniq` out) so that [`crate::rule_id`] gives the whole
//! class ONE stable signature.
//!
//! A protected path is an Ask, not a Deny: the path match is certain, the HARM
//! is not. blastguard cannot tell from the tool call whether an edit
//! strengthens or disarms a gate. `Decision::hardened` collapses an Ask to a
//! Deny in every headless/agent context where nobody can answer.

pub(super) mod operand;
use super::{exclude, has_glob_meta, Ctx, Decision, Determination};
use crate::facts::protected::{class, ProtectedFacts};
use operand::{plain, unquoted_operand};

/// Evaluate one observed fact with the bundled protected rules. A fact no rule
/// covers, or one the engine cannot decide, is refused (`Ask`), never allowed.
pub(super) fn judge(action: &str, class: &str, detail: String) -> Decision {
    let facts = ProtectedFacts {
        action: action.to_string(),
        classes: vec![class.to_string()],
        detail,
    };
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Protected);
    match rules.evaluate_protected(&facts).0 {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "a protected-path check was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    }
}

/// The reason text of a system-harm hit: carries [`crate::model::SYSTEM_HARM_MARK`].
fn harm_detail(reason: String) -> String {
    format!("{reason} {}", crate::model::SYSTEM_HARM_MARK)
}

/// Verdict for a tool call that would MODIFY a protected gate/hook/policy path
/// (or a GitHub Actions workflow file), or `None` when the target is not one.
///
/// The target is judged as written AND at the path the kernel really writes,
/// with every symlink resolved ([`physical_landing`], base = the segment's raw
/// cwd). When the resolution itself fails (a symlink loop, an unreadable
/// component, any I/O error other than "does not exist yet") the write is
/// Undetermined and Asks - "could not resolve" is never read as "not a
/// protected path" (CLAUDE.md section 3). A target with an unexpanded
/// `$`/backtick, or a relative one with no known base, cannot be placed and
/// keeps the lexical answer.
pub(super) fn protected_path_block(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    protected_path_block_at(ctx, action, path, path)
}

/// [`protected_path_block`] with the path to RESOLVE given separately from the
/// path to JUDGE as written (a redirect after a `cd` is resolved from the
/// `cd`'s directory with its own `..` applied after the symlinks).
pub(super) fn protected_path_block_at(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
    physical: &str,
) -> Option<Decision> {
    if let Some(d) = protected_path_lexical_block(ctx, action, path) {
        return Some(d);
    }
    let physical = unquoted_operand(physical).unwrap_or_else(|| physical.to_string());
    let path = unquoted_operand(path).unwrap_or_else(|| path.to_string());
    let (physical, path) = (physical.as_str(), path.as_str());
    match physical_landing(physical, ctx.raw_base.as_deref())? {
        Determination::Known(real) => protected_verdict(
            ctx,
            action,
            &format!("{path}, which resolves to {real}"),
            &real,
        ),
        Determination::Undetermined(u) => Some(judge(
            action,
            class::PROTECTED_UNRESOLVED,
            format!(
                "{action} target ({path}) could not be resolved through its symlinks ({u}) — \
blastguard cannot tell whether it lands on a gate/config file it protects or on a GitHub \
Actions workflow, so it refuses to guess"
            ),
        )),
    }
}

/// [`protected_path_block`] without the symlink resolution: the path judged
/// only as written. Used where the target's base is NOT known (an unplaceable
/// redirect, which is asked about separately).
pub(super) fn protected_path_lexical_block(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
) -> Option<Decision> {
    // The shell removes the quotes before the command sees the path, so the
    // unquoted spelling is judged too.
    protected_verdict(ctx, action, path, path).or_else(|| {
        unquoted_operand(path).and_then(|plain| protected_verdict(ctx, action, &plain, &plain))
    })
}

/// `shown` is the spelling put in the reason, `judged` the path matched.
fn protected_verdict(ctx: &Ctx<'_>, action: &str, shown: &str, judged: &str) -> Option<Decision> {
    // GitHub Actions workflow files: configuring GHA needs an explicit user
    // request. Unlike the protected-gate paths below, a worktree checkout does
    // NOT exempt this (the file is pushed to the same remote Actions).
    if exclude::is_workflow_path(judged) {
        return Some(judge(
            action,
            class::WORKFLOW_FILE,
            format!(
                "{action} targets a GitHub Actions workflow file ({shown}) — GitHub Actions \
configuration requires an explicit user request"
            ),
        ));
    }
    if exclude::is_protected_path(judged)
        && !ctx.in_worktree_checkout(judged)
        && !literal_dir_glob_in_worktree_checkout(ctx, judged)
    {
        Some(judge(
            action,
            class::PROTECTED_PATH,
            format!(
                "{action} targets a protected gate/config path ({shown}) — it controls which hooks, \
gates or policies run, and blastguard cannot tell from the tool call whether this strengthens \
or disarms it, so it refuses to guess"
            ),
        ))
    } else {
        None
    }
}

/// The linked-worktree lift for a final-component glob under a literal
/// directory (`<wt>/.githooks/pre-*`): such a glob can only expand to entries
/// directly in its parent, so it is lifted exactly when that parent is strictly
/// inside a linked worktree checkout. A glob directly in the checkout root, or
/// one that is not a literal-dir glob, is not lifted.
fn literal_dir_glob_in_worktree_checkout(ctx: &Ctx<'_>, judged: &str) -> bool {
    let Some(glob) = super::ast::redirect_literal_dir_glob(judged) else {
        return false;
    };
    match glob.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => ctx.in_worktree_checkout(parent),
        _ => false,
    }
}

/// Upper bound on symlinks followed while resolving one path (Linux
/// `MAXSYMLINKS` is 40).
const MAX_SYMLINK_HOPS: usize = 40;

/// The path the kernel really writes for `target`: every symlink resolved
/// (including a final file symlink whose target does not exist yet), `..`
/// applied to the real directories. `None` when the target cannot be placed (an
/// unexpanded `$`/backtick, or a relative path with no known absolute base).
/// `Undetermined` when the resolution fails (a loop, an unreadable link, any I/O
/// error other than "does not exist yet").
pub(super) fn physical_landing(target: &str, base: Option<&str>) -> Option<Determination<String>> {
    use std::path::{Component, Path, PathBuf};
    let target = plain(target);
    let target: &str = &target;
    if target.is_empty() || target.contains('$') || target.contains('`') {
        return None;
    }
    let start = if target.starts_with('/') {
        PathBuf::from(target)
    } else {
        let base = base.filter(|b| b.starts_with('/'))?;
        Path::new(base).join(target)
    };
    enum Step {
        Root,
        Parent,
        Name(std::ffi::OsString),
    }
    fn push_front(pending: &mut std::collections::VecDeque<Step>, p: &Path) {
        for c in p.components().rev() {
            match c {
                Component::RootDir | Component::Prefix(_) => pending.push_front(Step::Root),
                Component::CurDir => {}
                Component::ParentDir => pending.push_front(Step::Parent),
                Component::Normal(n) => pending.push_front(Step::Name(n.to_os_string())),
            }
        }
    }
    let mut pending = std::collections::VecDeque::new();
    push_front(&mut pending, &start);
    let mut resolved = PathBuf::from("/");
    let mut missing_depth = 0usize;
    let mut hops = 0usize;
    while let Some(step) = pending.pop_front() {
        match step {
            Step::Root => {
                resolved = PathBuf::from("/");
                missing_depth = 0;
            }
            Step::Parent => {
                resolved.pop();
                missing_depth = missing_depth.saturating_sub(1);
            }
            Step::Name(name) => {
                let candidate = resolved.join(&name);
                if missing_depth > 0 {
                    resolved = candidate;
                    missing_depth += 1;
                    continue;
                }
                match std::fs::symlink_metadata(&candidate) {
                    Ok(m) if m.file_type().is_symlink() => {
                        hops += 1;
                        if hops > MAX_SYMLINK_HOPS {
                            return Some(Determination::undetermined(format!(
                                "more than {MAX_SYMLINK_HOPS} symlinks followed at `{}` — a \
symlink loop",
                                candidate.display()
                            )));
                        }
                        match std::fs::read_link(&candidate) {
                            Ok(link) => push_front(&mut pending, &link),
                            Err(e) => {
                                return Some(Determination::undetermined(format!(
                                    "symlink `{}` could not be read ({e})",
                                    candidate.display()
                                )))
                            }
                        }
                    }
                    Ok(_) => resolved = candidate,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        missing_depth = 1;
                        resolved = candidate;
                    }
                    Err(e) => {
                        return Some(Determination::undetermined(format!(
                            "`{}` could not be inspected ({e})",
                            candidate.display()
                        )))
                    }
                }
            }
        }
    }
    Some(Determination::Known(resolved.display().to_string()))
}

/// System-directory classifier for a write to `target`: a system-harm Deny when
/// the write lands inside a system directory (or on a raw disk) and no
/// confined root covers it, an Ask for a new per-user LaunchAgents plist, and
/// `None` otherwise. A glob in a DIRECTORY component (`/et?/f`, `/[e]tc/f`) is
/// read against the real filesystem: when every directory it names is a system
/// directory the write lands there whichever one the shell picks.
pub(super) fn system_path_block(action: &str, target: &str, ctx: &Ctx) -> Option<Decision> {
    let target = plain(target);
    let target: &str = &target;
    if let Some(ask) = launch_agents_new_file_ask(action, target) {
        return Some(ask);
    }
    if has_glob_meta(target) {
        if let Some(expanded) = operand::expand_dir_globs(target) {
            if expanded
                .iter()
                .all(|p| crate::scope::is_inside_system_dir(p))
                && expanded
                    .iter()
                    .all(|p| ctx.confined_root(action, &[p.as_str()]).is_none())
            {
                return Some(judge(
                    action,
                    class::SYSTEM_GLOB,
                    harm_detail(format!(
                        "'{action} {target}' writes into a system directory - the glob expands to \
{} (every match is a system directory); a NEW file there is itself the change",
                        expanded.join(", ")
                    )),
                ));
            }
        }
    }
    if !crate::scope::is_inside_system_dir(target) && !super::harm_mark::is_raw_disk(target) {
        return None;
    }
    if ctx.confined_root(action, &[target]).is_some() {
        return None;
    }
    Some(judge(
        action,
        class::SYSTEM_NEW_FILE,
        harm_detail(format!(
            "'{action} {target}' writes into a system directory - a NEW file there is itself the \
change (a `sudoers.d`/`paths.d` drop-in, a LaunchDaemon plist, a binary shadowing one on \
$PATH), so whether the old bytes were recoverable does not make it safe"
        )),
    ))
}

/// Ask for a write that creates a NEW file inside a per-user
/// `Library/LaunchAgents` directory, or `None` otherwise.
pub(super) fn launch_agents_new_file_ask(action: &str, target: &str) -> Option<Decision> {
    let target = plain(target);
    let target: &str = &target;
    let expanded;
    let target = match target.strip_prefix("~/") {
        Some(rest) => match std::env::var("HOME") {
            Ok(home) if home.starts_with('/') => {
                expanded = format!("{}/{rest}", home.trim_end_matches('/'));
                expanded.as_str()
            }
            _ => return None,
        },
        None => target,
    };
    let norm = exclude::normalize(target);
    if !norm.starts_with('/') || crate::scope::is_inside_system_dir(&norm) {
        return None;
    }
    let parts: Vec<&str> = norm.split('/').filter(|c| !c.is_empty()).collect();
    let inside = parts
        .windows(3)
        .any(|w| w[0].eq_ignore_ascii_case("Library") && w[1].eq_ignore_ascii_case("LaunchAgents"));
    if !inside {
        return None;
    }
    match std::fs::symlink_metadata(&norm) {
        Ok(_) => None,
        Err(e) => {
            let why = if e.kind() == std::io::ErrorKind::NotFound {
                "a NEW file there".to_string()
            } else {
                format!("a file whose existence could not be read ({e})")
            };
            Some(judge(
                action,
                class::LAUNCH_AGENTS,
                format!(
                    "'{action} {target}' creates {why} in a LaunchAgents directory — launchd runs \
a plist placed there at every login (persistence), so blastguard asks before installing one"
                ),
            ))
        }
    }
}

/// [`system_path_block`] applied to the REAL landing of `target` (symlinks
/// resolved). `Err` carries the reason the resolution could not be completed;
/// the caller turns that into an Ask.
pub(super) fn real_system_path_block(
    action: &str,
    target: &str,
    ctx: &Ctx,
) -> Result<Option<Decision>, String> {
    landing_system_block(
        action,
        physical_landing(target, ctx.raw_base.as_deref()),
        ctx,
    )
}

fn landing_system_block(
    action: &str,
    landing: Option<Determination<String>>,
    ctx: &Ctx,
) -> Result<Option<Decision>, String> {
    match landing {
        None => Ok(None),
        Some(Determination::Known(real)) => {
            // macOS firmlink: `/System/Volumes/Data/<x>` is `/<x>`.
            let rooted = match real.strip_prefix("/System/Volumes/Data/") {
                Some(rest) => format!("/{rest}"),
                None => real,
            };
            Ok(system_path_block(action, &rooted, ctx))
        }
        Some(Determination::Undetermined(u)) => Err(u.to_string()),
    }
}

/// The system-directory verdict for `path` as written AND at its real landing.
/// Unresolvable is Ask, never Allow (CLAUDE.md section 3).
pub(super) fn system_landing_block(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    if let Some(deny) = system_path_block(action, path, ctx) {
        return Some(deny);
    }
    match real_system_path_block(action, path, ctx) {
        Ok(verdict) => verdict,
        Err(why) => Some(judge(
            action,
            class::SYSTEM_UNRESOLVED,
            format!(
                "{action} target ({path}) could not be resolved through its symlinks ({why}) — \
blastguard cannot tell whether it lands in a system directory, so it refuses to guess"
            ),
        )),
    }
}

/// The landing of the ENTRY named by `target` (the last component is the
/// thing a `mv` / `unlink` / `cp` acts on): the parent directory is resolved
/// through symlinks, the final component is not followed unless it leads to a
/// directory and `no_deref` is false (`mv x d` creates `d/x`).
pub(super) fn entry_landing(
    target: &str,
    base: Option<&str>,
    no_deref: bool,
) -> Option<Determination<String>> {
    let target = plain(target);
    let target: &str = &target;
    let (parent, name) = target.rsplit_once('/').unwrap_or((".", target));
    if name.is_empty() || name == "." || name == ".." {
        return physical_landing(target, base);
    }
    let parent = if parent.is_empty() { "/" } else { parent };
    let parent_real = match physical_landing(parent, base)? {
        Determination::Known(p) => p,
        undetermined => return Some(undetermined),
    };
    let entry = format!("{}/{name}", parent_real.trim_end_matches('/'));
    match std::fs::symlink_metadata(&entry) {
        Ok(m) if m.file_type().is_symlink() => {}
        Ok(_) => return Some(Determination::Known(entry)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some(Determination::Known(entry))
        }
        Err(e) => {
            return Some(Determination::undetermined(format!(
                "`{entry}` could not be inspected ({e})"
            )))
        }
    }
    if no_deref {
        return Some(Determination::Known(entry));
    }
    let followed = match physical_landing(&entry, None)? {
        Determination::Known(real) => real,
        undetermined => return Some(undetermined),
    };
    match std::fs::metadata(&followed) {
        Ok(m) if m.is_dir() => Some(Determination::Known(followed)),
        Ok(_) => Some(Determination::Known(entry)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Determination::Known(entry)),
        Err(e) => Some(Determination::undetermined(format!(
            "`{followed}` (the target of the symlink `{entry}`) could not be inspected ({e})"
        ))),
    }
}

/// [`system_landing_block`] for the ENTRY a `mv` / `unlink` / `cp` acts on
/// ([`entry_landing`]). Unresolvable is Ask, never Allow (CLAUDE.md section 3).
pub(super) fn system_entry_landing_block(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
    no_deref: bool,
) -> Option<Decision> {
    if let Some(deny) = system_path_block(action, path, ctx) {
        return Some(deny);
    }
    let landing = entry_landing(path, ctx.raw_base.as_deref(), no_deref);
    match landing_system_block(action, landing, ctx) {
        Ok(verdict) => verdict,
        Err(why) => Some(judge(
            action,
            class::SYSTEM_UNRESOLVED,
            format!(
                "{action} target ({path}) could not be resolved through its symlinks ({why}) — \
blastguard cannot tell whether it lands in a system directory, so it refuses to guess"
            ),
        )),
    }
}

fn cwd_joined(ctx: &Ctx<'_>, path: &str) -> Option<String> {
    if path.starts_with('/') || path.starts_with('~') || path.contains('$') {
        return None;
    }
    let base = ctx.raw_base.as_deref().filter(|b| b.starts_with('/'))?;
    Some(format!("{}/{path}", base.trim_end_matches('/')))
}

/// Whether `hit` matches `path` under any spelling the command could mean: as
/// written, unquoted, joined onto the cwd, or expanded from a glob.
fn hit_any_spelling(ctx: &Ctx<'_>, path: &str, hit: impl Fn(&str) -> bool) -> bool {
    let unquoted = unquoted_operand(path);
    let found = [Some(path), unquoted.as_deref()]
        .into_iter()
        .flatten()
        .any(|p| {
            hit(p)
                || cwd_joined(ctx, p).is_some_and(|abs| hit(&abs))
                || glob_spelling_hits(ctx, p).iter().any(|e| hit(e))
        });
    found
}

fn glob_spelling_hits(ctx: &Ctx<'_>, p: &str) -> Vec<String> {
    if !has_glob_meta(p) {
        return Vec::new();
    }
    let abs = if let Some(rest) = p.strip_prefix("~/") {
        ctx.scope
            .home_real()
            .map(|h| format!("{}/{rest}", h.trim_end_matches('/')))
    } else if p.starts_with('/') {
        Some(p.to_string())
    } else {
        cwd_joined(ctx, p)
    };
    abs.and_then(|a| operand::expand_glob_path(&a))
        .unwrap_or_default()
}

/// An operand that disarms a protected path without writing to it (a hook made
/// non-executable, a protected file removed or truncated).
pub(super) fn protected_disarm_deny(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    let hit = |p: &str| exclude::is_protected_path(p) && !ctx.in_worktree_checkout(p);
    if hit_any_spelling(ctx, path, hit) {
        Some(judge(
            action,
            class::DISARM,
            format!(
                "{action} disarms a protected gate/config path ({path}) without writing to it — \
it controls which hooks, gates or policies run, so blastguard refuses"
            ),
        ))
    } else {
        None
    }
}

/// An operand that destroys a directory tree holding protected paths.
pub(super) fn protected_tree_deny(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    let hit = |p: &str| {
        (exclude::is_protected_path(p) || exclude::holds_protected_paths(p))
            && !ctx.in_worktree_checkout(p)
    };
    if hit_any_spelling(ctx, path, hit) {
        Some(judge(
            action,
            class::TREE,
            format!(
                "{action} destroys a directory tree holding protected gate/config paths ({path}) — \
it controls which hooks, gates or policies run, so blastguard refuses"
            ),
        ))
    } else {
        None
    }
}

/// Ask for a `mv` whose source is the worktree storage root, a linked worktree
/// checkout, an ancestor of the storage root, or a worktree-named directory
/// that cannot be placed.
pub(super) fn worktree_move_ask(ctx: &Ctx<'_>, action: &str, src: &str) -> Option<Decision> {
    let subject = if has_glob_meta(src) {
        glob_literal_prefix(src)?
    } else {
        src.to_string()
    };
    let base = ctx.base_for("mv");
    let refuse = |what: &str| {
        Some(judge(
            action,
            class::WORKTREE_MOVE,
            format!(
                "{action} {src} moves {what} — each linked worktree's `.git` link and git's worktree \
registry would point at a path that no longer exists, and uncommitted work goes with it; \
blastguard cannot tell that this is intended and refuses to guess"
            ),
        ))
    };
    match ctx.scope.classify_worktree(&subject, base) {
        Determination::Known(super::Placement::IsRoot { .. }) => {
            return refuse("the worktree storage root holding every linked worktree");
        }
        Determination::Known(super::Placement::Inside { .. }) => {
            match ctx.scope.is_linked_worktree_checkout(&subject, base) {
                Determination::Known(true) => return refuse("a linked worktree checkout"),
                Determination::Known(false) => return None,
                Determination::Undetermined(_) => {}
            }
        }
        Determination::Known(super::Placement::Outside { path }) => {
            // An ANCESTOR of the storage root takes every linked worktree with it.
            if ctx.scope.holds_worktree_root(&path) {
                return refuse("a directory holding the worktree storage root (and every linked worktree in it)");
            }
            return None;
        }
        Determination::Undetermined(_) => {}
    }
    if subject.contains("worktrees") {
        if let Determination::Known(true) = ctx.scope.holds_no_linked_worktree(&subject, base) {
            return None;
        }
        return Some(judge(
            action,
            class::WORKTREE_MOVE_UNPLACED,
            format!(
                "{action} {src} names a worktree directory that could not be placed — blastguard \
cannot tell whether it moves linked worktrees away, and refuses to guess"
            ),
        ));
    }
    None
}

/// Ask for an operation that re-owns a protected path (`chown` / `chgrp`).
pub(super) fn protected_reown_ask(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    if ctx.in_worktree_checkout(path) {
        return None;
    }
    let reaches = exclude::is_protected_path(path)
        || exclude::holds_protected_paths(path)
        || (has_glob_meta(path)
            && glob_literal_prefix(path)
                .map(|p| exclude::touches_protected(&p))
                .unwrap_or(false));
    if !reaches {
        return None;
    }
    Some(judge(
        action,
        class::REOWN,
        format!(
            "{action} re-owns a protected gate/config path ({path}) — whether that disarms the \
gate depends on the new owner and on which account its loader runs as, neither of which is \
on the command line, so blastguard refuses to guess and asks"
        ),
    ))
}

/// The verdict for a whole-tree copy landing in `dir`: the protected-path
/// verdict when `dir` itself is protected, an Ask when it only holds protected
/// paths.
pub(super) fn protected_landing_block(ctx: &Ctx<'_>, action: &str, dir: &str) -> Option<Decision> {
    let dir = plain(dir);
    let dir: &str = &dir;
    if ctx.in_worktree_checkout(dir) {
        return None;
    }
    if exclude::is_protected_path(dir) {
        return protected_path_block(ctx, action, dir);
    }
    if exclude::holds_protected_paths(dir) {
        return Some(judge(
            action,
            class::LANDING_TREE,
            format!(
                "{action} lands a whole tree in {dir}, which holds protected gate/config paths — \
blastguard cannot tell from the command line which files the copy creates there, and refuses \
to guess"
            ),
        ));
    }
    None
}

/// Ask for a patch applied from a directory that is an ancestor of
/// `~/.claude`: the files it writes are named inside the patch, not on the
/// command line.
pub(super) fn protected_ancestor_landing_ask(
    ctx: &Ctx<'_>,
    action: &str,
    dir: &str,
) -> Option<Decision> {
    let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/'))?;
    let claude = format!("{}/.claude", home.trim_end_matches('/'));
    let ancestor_of = |d: &str, target: &str| {
        let d = d.trim_end_matches('/');
        d.is_empty() || target == d || target.starts_with(&format!("{d}/"))
    };
    let mut targets = vec![claude.clone()];
    if let Ok(real) = std::fs::canonicalize(&claude) {
        targets.push(real.to_string_lossy().into_owned());
    }
    let mut dirs = vec![dir.to_string()];
    if let Some(Determination::Known(real)) = physical_landing(dir, ctx.raw_base.as_deref()) {
        dirs.push(real);
    }
    let hit = dirs
        .iter()
        .any(|d| targets.iter().any(|t| ancestor_of(d, t)));
    hit.then(|| {
        judge(
            action,
            class::ANCESTOR_LANDING,
            format!(
                "{action} runs in {dir}, a directory above ~/.claude — the files it writes are named \
inside the patch, not on the command line, so blastguard cannot tell whether it rewrites a \
protected gate/config path and refuses to guess"
            ),
        )
    })
}

/// The literal directory prefix of a wildcard operand: the components before
/// the first component that carries a glob metacharacter. `None` when the very
/// first component is already a pattern (`*`, `*.rs`) - there is nothing literal
/// to anchor on.
pub(super) fn glob_literal_prefix(tok: &str) -> Option<String> {
    let mut literal: Vec<&str> = Vec::new();
    for comp in tok.split('/') {
        if has_glob_meta(comp) {
            break;
        }
        literal.push(comp);
    }
    if literal.is_empty() {
        return None;
    }
    Some(literal.join("/"))
}

/// A wildcard operand whose literal prefix lies inside a protected tree.
pub(super) fn protected_glob_deny(action: &str, tok: &str) -> Option<Decision> {
    let tok = plain(tok);
    let tok: &str = &tok;
    if !has_glob_meta(tok) {
        return None;
    }
    let prefix = glob_literal_prefix(tok)?;
    if exclude::touches_protected(&prefix) {
        Some(judge(
            action,
            class::GLOB_PROTECTED,
            format!(
                "{action} is a wildcard ({tok}) expanding inside a protected gate/config tree — \
it controls which hooks, gates or policies run, so blastguard refuses"
            ),
        ))
    } else {
        None
    }
}
