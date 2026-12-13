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

/// Verdict for a tool call that would MODIFY a protected gate/hook/policy path,
/// or `None` when the target is not one.
///
/// The wording is shared by every call site (Write, Edit/MultiEdit/
/// NotebookEdit, truncating redirect, append redirect, `cp`/`mv` destination,
/// `tee`, `sed -i`, `sort -o`, `uniq` out) so that [`crate::rule_id`] gives the
/// whole class ONE stable signature.
///
/// # Why this is an `Ask` and not a `Deny`
///
/// The path match is certain; the HARM is not. blastguard can establish that
/// `.githooks/pre-push` decides whether a gate runs, but it cannot establish
/// what the incoming bytes DO to it — the resulting content is not derivable
/// from the tool call alone, and this crate performs no filesystem I/O
/// (`exclude.rs:409-413`). Adding a crate to a gate's crate list STRENGTHENS the
/// gate; inserting `exit 0` above it DISARMS it. Both arrive here as "an Edit
/// targets a protected path".
///
/// Collapsing those two into `Deny` recorded "blastguard knows this is bad" for
/// a case where it knew only "blastguard cannot tell", which is the same
/// two-answers-for-three-situations defect [`crate::model`] was written to
/// remove. It also made every such change reachable only by a human editing the
/// file by hand — which is strictly LESS auditable than an agent's edit, because
/// a hand edit leaves no diff, no test run and no commit trail.
///
/// This is not a softening. [`crate::interactive::ask_available`] resolves `Ask`
/// to `Deny` in every context where no human can answer — headless `claude -p`,
/// cron, condukt workers, SDK sessions — so the restrictive resolution CLAUDE.md
/// requires still holds wherever the autonomous-agent threat model applies. What
/// changes is only the interactive case, where the human who owns the gate gets
/// to see the diff and decide.
///
/// DESTRUCTION of a protected path is a different question and keeps its `Deny`:
/// see [`protected_disarm_deny`] and [`protected_tree_deny`], where the outcome
/// IS established by the command alone (a deleted file stops running; a
/// recursive delete takes every protected path under it).
///
/// # Symlinks (user ruling 2026-11-01)
///
/// The path is judged TWICE: lexically as written (case-fold, `..`, trailing
/// slash — [`exclude::is_workflow_path`] / [`exclude::is_protected_path`]), and
/// again at the path the kernel really writes, with every symlink resolved
/// ([`physical_landing`], base = the segment's raw cwd). Either match Asks, so
/// `wf/ci.yml` with `wf -> .github/workflows`, a file symlink onto
/// `.claude/settings.json`, and a chain of links are all the same write as the
/// direct spelling. A redirect after a `cd` is resolved from the `cd`'s
/// directory with its own `..` applied after the symlinks
/// ([`protected_path_block_at`]), so `cd link3 && echo x > ../settings.json`
/// is judged where it lands. When the resolution itself fails (a symlink loop, an
/// unreadable component, any I/O error other than "does not exist yet") the
/// write is Undetermined and Asks — "could not resolve" is never read as "not
/// a protected path" (CLAUDE.md §3). A target with an unexpanded `$`/backtick,
/// or a relative one with no known base, cannot be placed and keeps the
/// lexical verdict alone.
pub(super) fn protected_path_block(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    protected_path_block_at(ctx, action, path, path)
}

/// Deny when `path` (judged lexically and through its symlinks, like
/// [`protected_path_block`]) is in the session transcript tree, and `None` for
/// every other finding. For writers whose own stage does not consult
/// [`protected_path_block`] (`tar -C`, `unzip -d`, `chmod`, `chown`, ...).
pub(super) fn transcript_path_block(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    protected_path_observed_at(ctx, action, path, path)
        .filter(|o| o.class == class::TRANSCRIPT_TREE)
        .map(|o| o.decide(action))
}

/// [`protected_path_block`] with the two judgements fed different spellings:
/// `path` is judged lexically, `physical` is resolved through its symlinks.
/// They differ for a redirect after a `cd` ([`physical_redirect_spelling`]):
/// the lexical form has `..` collapsed against the `cd` text, the physical one
/// keeps it so it is applied to the directory the `cd` really entered.
pub(super) fn protected_path_block_at(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
    physical: &str,
) -> Option<Decision> {
    protected_path_observed_at(ctx, action, path, physical).map(|o| o.decide(action))
}

/// One classifier observation about a path, BEFORE any rule has decided what it
/// means. [`Observed::decide`] hands it to the `protected` rules ([`judge`]); the
/// redirect call site (`redirect_call.rs`) hands the same observation to the
/// `redirect` rules instead.
pub(super) struct Observed {
    /// A [`class`] word.
    pub(super) class: &'static str,
    /// The reason text (names the action and the path).
    pub(super) detail: String,
}

impl Observed {
    /// Let `rules/protected.toml` decide this observation.
    pub(super) fn decide(self, action: &str) -> Decision {
        judge(action, self.class, self.detail)
    }
}

fn observed(class: &'static str, detail: String) -> Observed {
    Observed { class, detail }
}

/// [`protected_path_block_at`] up to the observation (no rule has run).
pub(super) fn protected_path_observed_at(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
    physical: &str,
) -> Option<Observed> {
    if let Some(d) = protected_path_lexical_observed(ctx, action, path) {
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
        Determination::Undetermined(u) => Some(observed(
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
/// redirect, which is asked about separately), so resolving it against the
/// session cwd would judge a different file.
pub(super) fn protected_path_lexical_block(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
) -> Option<Decision> {
    protected_path_lexical_observed(ctx, action, path).map(|o| o.decide(action))
}

/// [`protected_path_lexical_block`] up to the observation (no rule has run).
pub(super) fn protected_path_lexical_observed(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
) -> Option<Observed> {
    // The shell removes the quotes before the command sees the path, so the
    // unquoted spelling is judged too (`"settings".json`, `{C}/"hooks"/x`;
    // backlog 5c848034). One place, so every destination / target caller
    // (cp, mv, ln, tee, install, rsync, git write targets, …) agrees.
    protected_verdict(ctx, action, path, path).or_else(|| {
        unquoted_operand(path).and_then(|plain| protected_verdict(ctx, action, &plain, &plain))
    })
}

/// The shared verdict: `judged` is the path tested against the workflow and
/// protected lists, `shown` is how it is named in the reason.
fn protected_verdict(ctx: &Ctx<'_>, action: &str, shown: &str, judged: &str) -> Option<Observed> {
    // GitHub Actions workflow files: configuring GHA needs an explicit user
    // request. Unlike the protected-gate paths below, a worktree checkout does
    // NOT exempt this (the file is pushed to the same remote Actions), and every
    // write site that already routes through this function (Write, Edit,
    // MultiEdit, redirects, tee, cp/mv, sed -i, sort -o, ...) inherits it.
    if exclude::is_workflow_path(judged) {
        return Some(observed(
            class::WORKFLOW_FILE,
            format!(
                "{action} targets a GitHub Actions workflow file ({shown}) — GitHub Actions \
configuration requires an explicit user request"
            ),
        ));
    }
    // Session transcripts: no worktree lift (they are never a checkout's own file).
    let homes: Vec<&str> = ctx.scope.home_real().into_iter().collect();
    if exclude::is_transcript_path_for(judged, &homes, ctx.caller) {
        return Some(observed(
            class::TRANSCRIPT_TREE,
            format!(
                "{action} targets the session transcript tree ({shown}) — ~/.claude/projects/ is the \
proof root for session evidence, and an agent that can write it can forge its own proof"
            ),
        ));
    }
    if exclude::is_protected_path(judged)
        && !ctx.in_worktree_checkout(judged)
        && !literal_dir_glob_in_worktree_checkout(ctx, judged)
    {
        Some(observed(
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

/// The linked-worktree lift ([`Ctx::in_worktree_checkout`], user ruling
/// 2026-10-03) for a final-component glob under a literal directory
/// (`super::ast::redirect_literal_dir_glob`, user ruling 2026-11-19): such a
/// glob can only expand to entries directly in its parent, so it is lifted
/// exactly when that parent is strictly inside a linked worktree checkout
/// (`<wt>/.githooks/pre-*`; user ruling 2026-11-20, backlog 2e704124). A
/// glob directly in the checkout root, or one that is not a literal-dir glob,
/// is not lifted.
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
/// `MAXSYMLINKS` is 40; macOS stops at 32, so nothing the kernel can open is
/// cut short). Exceeding it is how a loop is detected.
const MAX_SYMLINK_HOPS: usize = 40;

/// The path the kernel really writes for `target`, every symlink resolved —
/// INCLUDING a final file symlink whose target does not exist yet (followed
/// through `read_link`, since a write through it creates the target) — with
/// any not-yet-existing tail kept as written. `..` is applied PHYSICALLY to the
/// resolved prefix, not lexically to the text.
///
/// `None` = not a path this can place (an unexpanded `$`/backtick, or relative
/// with no absolute base). `Undetermined` = the filesystem could not answer: a
/// symlink loop, a `read_link`/`lstat` error other than "does not exist".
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
    /// One path component, owned (a `Component` borrows its path, and link
    /// targets are spliced in as the walk proceeds).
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
    // How many trailing components of `resolved` do not exist. Nothing below a
    // missing component can be a symlink, so those are appended unexamined; a
    // `..` that climbs back out of them returns to examining (a writer that
    // creates parents, as `mkdir -p` would, then meets the real components).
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
                            // `resolved` stays the link's parent: a relative
                            // link target is resolved from there, an absolute
                            // one restarts at `/` via its RootDir component.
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

/// Deny reason for a write that lands in a SYSTEM directory, or `None` when the
/// target is elsewhere.
///
/// Sits beside [`protected_path_block`] as the second reason a write is
/// surfaced no matter how recoverable it is, and is checked in the same place
/// for the same reason: [`crate::reversible`] can only see bytes that already
/// exist, and the payload here is the file's existence rather than its content
/// (`/etc/sudoers.d/evil` destroys nothing and grants root).
///
/// Deny rather than the neighbouring `Ask`: see
/// [`crate::scope::is_inside_system_dir`] for why the ambiguity that makes
/// `Ask` honest for a gate-config path has no counterpart here.
///
/// A target the session legitimately owns escapes — a project checked out at
/// `/opt/myproj` is a safe root like any other, and `confined_root` is what
/// decides that. The escape is asked only for paths this predicate already
/// matched, so it can never ADMIT a system path that was not confined.
///
/// The Deny carries [`crate::model::SYSTEM_HARM_MARK`], so a repeat of it is
/// never downgraded to an Ask (user ruling 2026-11-07).
///
/// It also answers the per-user persistence directory: see
/// [`launch_agents_new_file_ask`], checked first and NOT escapable through
/// `confined_root`. That answer is an `Ask`, not a `Deny`.
pub(super) fn system_path_block(action: &str, target: &str, ctx: &Ctx) -> Option<Decision> {
    system_path_observed(action, target, ctx).map(|o| o.decide(action))
}

/// [`system_path_block`] up to the observation (no rule has run).
pub(super) fn system_path_observed(action: &str, target: &str, ctx: &Ctx) -> Option<Observed> {
    let target = plain(target);
    let target: &str = &target;
    if let Some(ask) = launch_agents_observed(action, target) {
        return Some(ask);
    }
    // A glob in a DIRECTORY component (`/et?/f`, `/[e]tc/f`) is read against the
    // real filesystem: when every directory it names is a system directory the
    // write lands there whichever one the shell picks (user ruling 2026-11-29,
    // backlog badf720d: system harm is Deny through every spelling).
    if has_glob_meta(target) {
        if let Some(expanded) = operand::expand_dir_globs(target) {
            if expanded
                .iter()
                .all(|p| crate::scope::is_inside_system_dir(p))
                && expanded
                    .iter()
                    .all(|p| ctx.confined_root(action, &[p.as_str()]).is_none())
            {
                return Some(observed(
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
    // A raw disk / partition device node is a system target too (f694f707).
    if !crate::scope::is_inside_system_dir(target) && !super::harm_mark::is_raw_disk(target) {
        return None;
    }
    if ctx.confined_root(action, &[target]).is_some() {
        return None;
    }
    Some(observed(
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
///
/// User ruling 2026-11-07 (backlog e34eb0be): a new plist there registers a
/// program launchd runs at every login (persistence), so it is `Ask` for the
/// direct and the interpreter forms alike (a subagent cannot answer an Ask, so
/// there it is Deny). The system-wide `/Library/LaunchAgents` lies inside a
/// system directory: this returns `None` for every system-directory path, so
/// [`system_path_block`] keeps answering those with its Deny, never this Ask.
///
/// Matching is on the absolute, normalised path: a `Library/LaunchAgents`
/// component pair followed by at least one more component, compared
/// ASCII-case-insensitively (the default macOS volume is case-insensitive, so
/// `library/launchagents` lands in the same directory). It is not tied to
/// `$HOME`: every user's LaunchAgents directory is the same hazard, and not
/// reading `$HOME` means an unset or odd `$HOME` cannot make this answer
/// `None`. A leading `~/` is expanded against `$HOME` when it is set; a
/// relative path is not judged here (same contract as
/// [`crate::scope::is_inside_system_dir`]).
///
/// Only a target that does NOT exist gets the Ask: an existing file there is
/// left to the caller's recoverability rules, which Deny an unrecoverable
/// overwrite — answering Ask first would downgrade that Deny. A target whose
/// existence cannot be read (`symlink_metadata` fails with anything other
/// than "not found") is also an Ask (CLAUDE.md §3).
pub(super) fn launch_agents_new_file_ask(action: &str, target: &str) -> Option<Decision> {
    launch_agents_observed(action, target).map(|o| o.decide(action))
}

/// [`launch_agents_new_file_ask`] up to the observation (no rule has run).
fn launch_agents_observed(action: &str, target: &str) -> Option<Observed> {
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
            Some(observed(
                class::LAUNCH_AGENTS,
                format!(
                    "'{action} {target}' creates {why} in a LaunchAgents directory — launchd runs \
a plist placed there at every login (persistence), so blastguard asks before installing one"
                ),
            ))
        }
    }
}

/// [`system_path_block`] applied to the path the kernel will really write
/// ([`physical_landing`]) instead of the text. `Err(reason)` when the real
/// landing could not be determined (a symlink loop, an unreadable link, an
/// `lstat` error other than "does not exist").
///
/// Backlog 2287ebae: [`system_path_block`] judges the LEXICAL path, so
/// `: > <proj>/esc/etc/new.conf` with `esc -> /` was Allow — the file does not
/// exist (recoverability says `NothingToDestroy`) and the text names no system
/// directory, yet the kernel creates `/etc/new.conf`. The literal spelling of
/// the same file is Deny.
///
/// The landing is the same resolver the protected-path axis uses, so a FINAL
/// file symlink whose target does not exist yet is followed too (`sysln ->
/// /etc/<absent>`, and chains of such links): a write through it creates that
/// target. Resolving only the deepest existing ancestor (the previous
/// `canonicalize` walk) stopped at the dangling link and never saw `/etc`.
///
/// `Ok(None)` also covers a target that cannot be placed (an unexpanded
/// `$`/backtick, or relative with no known base) — the caller's existing rules
/// for those stand.
pub(super) fn real_system_path_block(
    action: &str,
    target: &str,
    ctx: &Ctx,
) -> Result<Option<Decision>, String> {
    real_system_path_observed(action, target, ctx).map(|o| o.map(|o| o.decide(action)))
}

/// [`real_system_path_block`] up to the observation (no rule has run).
pub(super) fn real_system_path_observed(
    action: &str,
    target: &str,
    ctx: &Ctx,
) -> Result<Option<Observed>, String> {
    landing_system_observed(
        action,
        physical_landing(target, ctx.raw_base.as_deref()),
        ctx,
    )
}

/// [`system_path_block`] on an already-resolved landing (from
/// [`physical_landing`] or [`entry_landing`]); the `Ok`/`Err` contract of
/// [`real_system_path_block`].
fn landing_system_block(
    action: &str,
    landing: Option<Determination<String>>,
    ctx: &Ctx,
) -> Result<Option<Decision>, String> {
    landing_system_observed(action, landing, ctx).map(|o| o.map(|o| o.decide(action)))
}

fn landing_system_observed(
    action: &str,
    landing: Option<Determination<String>>,
    ctx: &Ctx,
) -> Result<Option<Observed>, String> {
    match landing {
        None => Ok(None),
        Some(Determination::Known(real)) => {
            // macOS: the writable data volume is mounted at `/` through firmlinks,
            // and some of its symlinks (`/home -> /System/Volumes/Data/home`)
            // canonicalise to the volume's own path. That prefix is NOT the sealed
            // `/System`; the path below it is what the root view shows, so it is
            // judged as such (`/System/Volumes/Data/private/etc/x` is still
            // `/private/etc/x`, a system directory).
            let rooted = match real.strip_prefix("/System/Volumes/Data/") {
                Some(rest) => format!("/{rest}"),
                None => real,
            };
            Ok(system_path_observed(action, &rooted, ctx))
        }
        Some(Determination::Undetermined(u)) => Err(u.to_string()),
    }
}

/// The system-directory axis for every WRITE-THROUGH write whose destination
/// is a path: the file tools (Write / Edit / MultiEdit / NotebookEdit, user
/// ruling 2026-11-01), the `cp` destination and the directory a `cp` / `mv` /
/// `install` / `ln` lands its sources in ([`super::fileops`], backlog
/// cfb98cd5). The entry a destination-REPLACING `mv` / `install` / `ln`
/// creates is judged by [`system_entry_landing_block`] instead, which does not
/// follow a symlink it replaces. The same rule, reason and directory
/// set as a Bash redirect — [`system_path_block`] on the path as written, then
/// [`real_system_path_block`] on the path the kernel really writes, so a
/// dangling file symlink, a chain of them, or a directory symlink into `/etc`
/// is the same Deny as the direct spelling. The `confined_root` exemption in
/// [`system_path_block`] applies unchanged (a project checked out under `/opt`).
///
/// The second step is also what places a RELATIVE destination: the lexical
/// [`system_path_block`] does not judge a relative path at all, and
/// [`real_system_path_block`] resolves it against `ctx.raw_base` (the cwd its
/// segment runs in), applying `..` to the real directories — exactly as it
/// does for a redirect target. Without it a `cp` whose destination climbs to
/// `/etc` through `..` from a deep cwd was Allow while the redirect onto the
/// same path was Deny (backlog cfb98cd5). A relative path with no known base
/// is not placed by this function (`Ok(None)` from [`real_system_path_block`]);
/// the caller's own rules for such an operand stand.
///
/// When the landing cannot be resolved (a symlink loop, an `lstat`/`read_link`
/// error other than "does not exist") the answer is Ask, never Allow: "could
/// not resolve" is not "not a system directory" (CLAUDE.md §3).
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

/// The directory entry a destination-REPLACING writer (`mv`, `install`,
/// `ln -f`) really creates for `target`: the PARENT resolved physically (every
/// ancestor symlink followed, `..` applied to the real directories, relative
/// spellings placed against `base`) with the final name appended UNFOLLOWED.
///
/// These verbs do not write through a symlink that already sits at the
/// destination — `rename(2)` (mv), unlink-then-create (install, both GNU and
/// BSD) and `ln -f`'s unlink-then-`symlink(2)` replace the LINK itself, so
/// `mv x venv/bin/python` with `python -> /opt/homebrew/bin/python3` writes
/// `venv/bin/python`, not `/opt/homebrew/bin/python3`. Following the final
/// link there, as [`physical_landing`] does for write-through writers (`cp`, a
/// redirect, the Write/Edit tools), judged the wrong file (a Deny false
/// positive). `ln` without `-f` onto an existing non-directory fails and
/// writes nothing, so the same model never under-judges it.
///
/// The one case where these verbs DO go through the final component: when it
/// is (or is a symlink to) an existing DIRECTORY, the entry lands INSIDE it
/// (`mv x d` creates `d/x`). Then the followed directory is returned, so a
/// `d -> /etc` is judged as `/etc`.
///
/// `no_deref` is the caller's parsed no-dereference flag (BSD/GNU `ln -n`,
/// `ln -h`, GNU `ln -T` / `--no-dereference` / `--no-target-directory`, BSD
/// `mv -h`, GNU `mv -T` / `--no-target-directory`, GNU `install
/// --no-target-directory`; user ruling 2026-11-20, backlog cfb98cd5). With it
/// a symlink at the final component is NOT followed even when it leads to a
/// directory: the verb replaces the link itself (`ln -sfn NEW current` with
/// `current -> /usr/local/bin` rewrites `current`, it creates nothing in
/// `/usr/local/bin`), so the entry under its physical parent is returned. A
/// real directory at the final component is returned as itself either way
/// (BSD `-h` lands inside it; GNU `-T` refuses to overwrite it).
///
/// A spelling whose last component is not a plain name (a trailing `/`, `.`,
/// `..`) names a directory and is resolved by [`physical_landing`] unchanged.
/// `None`/`Undetermined` follow [`physical_landing`]'s contract; an `lstat` /
/// `stat` of the entry that fails with anything but "does not exist" is
/// `Undetermined` (CLAUDE.md §3).
pub(super) fn entry_landing(
    target: &str,
    base: Option<&str>,
    no_deref: bool,
) -> Option<Determination<String>> {
    let target = plain(target);
    let target: &str = &target;
    // A bare name's parent is the cwd (`base`).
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
        // Absent (created here), a plain file (replaced), or a real directory
        // (landed inside — judged by the directory itself).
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
    // A symlink at the destination: replaced, unless it leads to a directory
    // and no no-dereference flag was given.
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

/// [`system_landing_block`] for a destination-REPLACING writer (`mv` /
/// `install` / `ln` destination, backlog cfb98cd5): the same lexical
/// [`system_path_block`] on the spelling, then the system-directory rule on
/// the entry the verb really creates ([`entry_landing`] — final symlink
/// replaced, not followed, unless it leads to a directory and `no_deref` is
/// false). Unresolvable is Ask, never Allow (CLAUDE.md §3).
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

/// A RELATIVE operand joined onto the segment's absolute cwd, so the protected
/// judgement sees the same path the absolute spelling gets: `settings.json` with
/// cwd `~/.claude` is `~/.claude/settings.json` (backlog ea96e65d), and
/// `hlink/../settings.json` is judged where [`exclude`]'s physical `..`
/// resolution (which needs an absolute path) lands it.
/// `None` for an absolute path, `~`/`$` spellings, or an unknown base (those
/// keep their lexical verdict alone).
fn cwd_joined(ctx: &Ctx<'_>, path: &str) -> Option<String> {
    if path.starts_with('/') || path.starts_with('~') || path.contains('$') {
        return None;
    }
    let base = ctx.raw_base.as_deref().filter(|b| b.starts_with('/'))?;
    Some(format!("{}/{path}", base.trim_end_matches('/')))
}

/// Whether `hit` holds for the operand as spelled, as joined onto the cwd, or
/// for either of those with its quotes removed ([`unquoted_operand`]).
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

/// The existing paths a wildcard spelling (`~/.cl?ude/settings.json`) expands
/// to, read from a directory listing ([`operand::expand_glob_path`]). The
/// protected globs match a literal spelling only, so the wildcard spelling of
/// a protected file must be judged on what it reaches (backlog 5ab1661f). Empty
/// when `p` has no glob, cannot be placed absolutely or nothing matches; a
/// listing that fails leaves the literal verdict, and the wildcard `rm` rules
/// behind this one still ask or deny what they cannot place.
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

/// Judges the operand with its PARENT directory canonicalised (symlinks
/// resolved) and returns a [`RealParent`] saying whether `hit` holds for the
/// real path (or that this could not be determined): `rm lnk/f` removes `f` inside the real directory `lnk`
/// points at, so that is the path judged. The final component is kept as
/// spelled (a symlink there is removed itself).
///
/// Three outcomes ([`RealParent`]): `Hit` (the real path is protected), `Miss`
/// (determined not protected), `Undetermined` (the parent could not be
/// resolved for a reason other than "it does not exist"). A parent that does
/// not exist (`NotFound`) is a FACT — there is no directory, so it cannot be a
/// symlink into a protected directory — and is a `Miss`. Any other error
/// (permission denied, symlink loop, ...) says nothing about where the path
/// lands, so it is `Undetermined` and the caller must resolve it restrictively.
fn real_parent_judge(ctx: &Ctx<'_>, path: &str, hit: impl Fn(&str) -> bool) -> RealParent {
    let unquoted = unquoted_operand(path);
    let mut undetermined: Option<String> = None;
    for p in [Some(path), unquoted.as_deref()].into_iter().flatten() {
        let abs = if p.starts_with('/') {
            Some(p.to_string())
        } else {
            cwd_joined(ctx, p)
        };
        let Some(abs) = abs else { continue };
        let ap = std::path::Path::new(&abs);
        let (Some(parent), Some(name)) = (ap.parent(), ap.file_name()) else {
            continue;
        };
        match std::fs::canonicalize(parent) {
            Ok(real) => {
                if hit(&real.join(name).to_string_lossy()) {
                    return RealParent::Hit;
                }
            }
            // Determined: no such directory, so nothing to be a symlink into.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                undetermined
                    .get_or_insert(format!("cannot resolve the parent directory of {p} ({e})"));
            }
        }
    }
    undetermined.map_or(RealParent::Miss, RealParent::Undetermined)
}

/// Result of judging an operand through its canonicalised parent directory.
enum RealParent {
    Hit,
    Miss,
    Undetermined(String),
}

/// Why the parent directory of `path` could not be resolved (an error other
/// than `NotFound`) while no spelling of it hit a protected path, or `None`.
/// A caller that would otherwise Allow must resolve this restrictively (Ask).
pub(super) fn protected_real_parent_undetermined(ctx: &Ctx<'_>, path: &str) -> Option<String> {
    let hit = |p: &str| exclude::is_protected_path(p) && !ctx.in_worktree_checkout(p);
    match real_parent_judge(ctx, path, hit) {
        RealParent::Undetermined(why) => Some(why),
        RealParent::Hit | RealParent::Miss => None,
    }
}

/// Deny reason for an operation that DISARMS a protected gate/hook/policy path
/// without writing a single byte to it, or `None` when the target is not one.
///
/// Round 3. Every rule up to 0.2.18 asked "do bytes land ON this file?" — Write,
/// Edit, `>`/`>>`, `cp`/`mv`/`install`/`ln` DESTINATION, `sed -i`. A guard does
/// not have to be rewritten to be switched off; it only has to stop running.
/// Deleting it, moving it out of the directory the loader looks in, clearing its
/// exec bit, or restoring it from the index all leave the bytes untouched (or
/// remove them wholesale) and are invisible to a destination-only rule.
///
/// Kept as its own wording — and its own [`crate::rule_id`] id — rather than
/// folded into [`protected_path_block`], because "an agent WROTE to the file that
/// decides whether the gates run" and "an agent made that file stop being read"
/// are different recurring failures and want different signatures.
pub(super) fn protected_disarm_deny(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    let hit = |p: &str| exclude::is_protected_path(p) && !ctx.in_worktree_checkout(p);
    // An operand of a verb whose operands were re-expressed against the tracked cwd
    // (`cd .githooks && rm ../src/f` arrives as `src/f`) is joined onto THAT base, not the raw one.
    let based = Ctx {
        raw_base: ctx.base_for(action).map(str::to_string),
        ..ctx.clone()
    };
    let ctx = &based;
    if hit_any_spelling(ctx, path, hit)
        || matches!(real_parent_judge(ctx, path, hit), RealParent::Hit)
    {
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

/// Deny reason for an operation that destroys a whole DIRECTORY TREE holding
/// protected paths.
///
/// Separate from [`protected_disarm_deny`] because the target is the CONTAINER,
/// not the file: `.claude` matches no protected glob, yet `rm -rf .claude` takes
/// `.claude/settings.json` and every `.claude/hooks/*` with it. The verdict is a
/// Deny rather than an Ask because a recursive delete of a directory removes
/// EVERYTHING under it — the protected paths are a subset of what goes, so there
/// is nothing to guess about.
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

/// Ask for a `mv` SOURCE that is a worktree storage root (the container of
/// every linked worktree under it) or a linked worktree checkout itself
/// (backlog ea96e65d). Moving either away leaves each worktree's `.git`
/// `gitdir:` link and the repository's worktree registry pointing at a path
/// that no longer exists, and takes uncommitted work with it — the same loss
/// `rm -rf` of a worktree is judged by. Placement reuses the rm side's
/// ([`crate::scope::SafeRoots::classify_worktree`] /
/// `is_linked_worktree_checkout`). A wildcard source is placed by its literal
/// prefix. A source whose spelling names a worktree store but cannot be placed
/// is also an Ask: "could not place" is not "not a worktree".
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
    // Not placeable under a storage root: ask the filesystem instead. An
    // observed plain directory (no linked checkout in or directly below it)
    // moves no worktree; anything unobserved keeps the Ask.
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

/// Verdict for a non-recursive `chown`/`chgrp` whose target is, holds, or globs
/// into a protected gate/config path.
///
/// **`Ask`, not `Deny`, and that is the whole point of the rule.** Whether
/// re-owning a gate file actually disarms it is not derivable from the command
/// line: it depends on who the new owner is, on which account the loader runs
/// as, and on which loader it is (git refuses a repository whose ownership it
/// finds "dubious"; a `.claude/hooks/*` script is executed off its permission
/// bits, not its owner). A `Deny` would assert a disarm that has not been shown
/// — but `Allow` is not the neutral answer either, it is the OPPOSITE unbacked
/// claim, and it is the one this arm used to make.
/// [`crate::model::Decision::Ask`] is the answer that is true: per its own doc,
/// it "is NOT a verdict about the command, it is a refusal to guess about one".
///
/// This closes a MIRROR GAP with the `chmod` arm next door, which has classified
/// its targets since round 3 while this verb kept measuring blast radius (`-R`)
/// only — so `chown nobody .githooks/pre-commit` was a plain `Allow`.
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

/// Verdict for a RECURSIVE copy whose landing directory is, or holds, protected
/// paths.
///
/// The two cases are genuinely different questions and get different answers:
///
///   * the landing directory IS protected (`.claude/hooks/`, `.githooks/`) —
///     every file the copy creates lands inside a protected tree, so this is a
///     positively recognised hazard: **Deny**;
///   * the landing directory merely HOLDS protected paths (`.claude/`) —
///     whether the copy overwrites `.claude/settings.json` depends on the
///     SOURCE tree's contents, which exist only on disk at run time and are not
///     derivable from the command line: **Ask**.
///
/// The second is the textbook case for the third answer (`model.rs`: "it is NOT
/// a verdict about the command, it is a refusal to guess about one"). It is not
/// a softer Deny: with no human in the loop `Decision::hardened` collapses it to
/// a Deny, so the restrictive resolution CLAUDE.md requires holds either way —
/// what `Ask` buys is that the two situations stay distinguishable downstream
/// instead of both being recorded as "blastguard knows this is bad".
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

/// Ask when `dir` is an ANCESTOR of the user's `$HOME/.claude` (`$HOME` itself,
/// `/`): a command that writes files named relative to `dir` (`git apply` of a
/// patch for `.claude/settings.json`) reaches `~/.claude` through a name that is
/// in the patch, not on the command line (backlog 5c848034). Judged at the
/// spelling and at the place its symlinks lead; `$HOME` unset or a `dir` that
/// cannot be placed is not asserted either way (the callers' own placement
/// Ask covers an unplaceable directory).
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
/// first component is already a pattern (`*`, `*.rs`) — there is nothing literal
/// left to judge, so the caller must not pretend it learned anything.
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

/// Deny reason for a WILDCARD operand aimed into a protected tree, or `None`.
///
/// Round 2 (adversarial verifier). `analyze_rm` skips glob operands before the
/// protected check — correctly, because a token containing `*` is not a literal
/// path and matching it against the protected globs can only ever FAIL and
/// thereby look clean — and it can afford to, because it has a blanket
/// "wildcard rm denies" backstop underneath. The `chmod` arm and the `mv` source
/// loop copied the first half of that reasoning and not the second: they handed
/// the raw `*`-bearing token to the protected check, got the guaranteed
/// non-match, and fell through to Allow. `chmod 000 .claude/*`,
/// `chmod 644 .claude/*` and `mv .claude/* /tmp/` were all ALLOW on 0.2.19,
/// while `chmod -x .githooks/*` denied only by the accident that the pattern
/// `.githooks/**` glob-matches the literal token `.githooks/*`.
///
/// What is knowable about a wildcard without running the shell is its LITERAL
/// PREFIX, and that is enough: `.claude/*` cannot expand to anything outside
/// `.claude`, so if the prefix is (or holds) protected paths the expansion
/// reaches them. This is a Deny rather than an Ask because it is the same
/// verdict the equivalent `rm` shape already gets, and a wildcard consuming a
/// protected directory's children is a positively recognised hazard, not an
/// unanalysable construct.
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
