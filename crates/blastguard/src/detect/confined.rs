//! Confined-ask helpers, split out of `detect.rs` (behavior-neutral move for
//! the file-growth cap; no logic change).

use super::Ctx;
use crate::model::Decision;

/// True for the verbs whose relative operands [`rewrite_relative_operands`]
/// has already re-expressed against the session cwd.
///
/// Kept as its own list rather than derived from [`verb_targets`] at runtime
/// (that function needs a token slice to answer), and pinned to it by
/// `verb_rewrite_list_matches_verb_targets` in the test module below — if a verb
/// is added to `verb_targets` and not here, that test fails rather than this
/// module silently resolving its operands against the wrong base.
/// The verdict for a rule whose only objection is the SHAPE of the command:
/// Allow when every target resolved strictly inside a safe root (ruling
/// 2026-12-08: it was an Ask), otherwise the Deny that rule always returned.
///
/// `verb` selects the base for relative operands (see [`Ctx::base_for`]);
/// `action` is what the Ask calls the operation.
pub(super) fn shape_deny_or_confined_ask<S: AsRef<str>>(
    ctx: &Ctx<'_>,
    verb: &str,
    action: &str,
    targets: &[S],
    deny_reason: &str,
) -> Decision {
    // Ruling 2026-12-08 (policy section 2: the main checkout stays a harm class):
    // a target physically inside the main checkout, seen from a linked worktree,
    // is a Deny whatever the safe-root placement says.
    let refusals: Vec<String> = targets
        .iter()
        .filter_map(|t| crate::main_tree::refusal(ctx.scope, t.as_ref(), ctx.base_for(verb), false))
        .collect();
    if !refusals.is_empty() {
        // An untracked main-tree file cannot be restored (ruling 2026-12-15): carry the
        // mark so the mission filter keeps this Deny; tracked files stay recoverable.
        let mark = crate::main_tree::UNRECOVERABLE_MARK;
        if refusals.iter().any(|r| r.contains(mark)) {
            return Decision::deny(format!("{deny_reason} {mark}"));
        }
        return Decision::deny(deny_reason);
    }
    // A target whose final component is a DANGLING symlink is not "strictly
    // inside" anything: the placement resolver (`main.rs::real_path`) reads the
    // missing tail under the link's own directory, but the kernel follows the
    // link and (for `truncate`, which creates) lands wherever it points, e.g. a
    // system directory. Undeterminable or dangling reads as not confined
    // (CLAUDE.md §3; docs/specs/blastguard-policy.md §1: Deny, never a false
    // "confined" Ask).
    if targets
        .iter()
        .any(|t| final_component_is_dangling_symlink(t.as_ref(), ctx.base_for(verb)))
    {
        return Decision::deny(deny_reason);
    }
    // Ruling 2026-12-08 (docs/specs/blastguard-policy.md section 1: no Ask; a target
    // that reaches no section 2 class is Allow): confined to a safe root -> Allow.
    // `action` is kept for the callers that still build an Ask with it.
    let _ = action;
    match ctx.confined_root(verb, targets) {
        Some(_) => Decision::Allow,
        None => Decision::deny(deny_reason),
    }
}

/// Is the path's last component a symlink that does not resolve (dangling, a
/// loop, or one whose `stat` fails)? A relative path is read against `base`.
/// An `lstat` that fails for any reason other than "does not exist" is also
/// answered `true` (undetermined is the restrictive side).
fn final_component_is_dangling_symlink(path: &str, base: Option<&str>) -> bool {
    let p = std::path::Path::new(path);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        match base {
            Some(b) => std::path::Path::new(b).join(p),
            None => return false,
        }
    };
    match std::fs::symlink_metadata(&abs) {
        Ok(m) if m.file_type().is_symlink() => std::fs::metadata(&abs).is_err(),
        Ok(_) => false,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

impl Decision {
    /// Second chance for a rule whose operand is NOT the thing destroyed
    /// (`chmod -R`, `chown -R`): if the shape-only Deny stands, retry the
    /// placement accepting a safe root itself.
    ///
    /// Written as a post-hoc widening rather than a flag on
    /// [`shape_deny_or_confined_ask`] so the narrow rule stays the default: a
    /// verb that must NOT accept its own root (every deleting verb) cannot pick
    /// this up by forgetting to pass `false`.
    pub(super) fn or_root_itself<S: AsRef<str>>(
        self,
        ctx: &Ctx<'_>,
        verb: &str,
        action: &str,
        targets: &[S],
    ) -> Decision {
        match self {
            Decision::Deny(reason) => match ctx.confined_root_or_root_itself(verb, targets) {
                Some(root) => confined_ask(action, &root, targets),
                None => Decision::Deny(reason),
            },
            other => other,
        }
    }
}

/// The `Ask` for a destructive command whose every target resolved inside a
/// safe root.
///
/// The wording is load-bearing in two ways: it names the ROOT (so the operator
/// can see what "confined" was measured against, rather than trusting the
/// word), and it carries the fixed phrase `is confined to`, which
/// [`crate::rule_id`] keys the `scoped-destructive-confined` id on.
pub(super) fn confined_ask<S: AsRef<str>>(action: &str, root: &str, targets: &[S]) -> Decision {
    Decision::ask(confined_ask_reason(action, root, targets))
}

/// The wording of [`confined_ask`] as text, for a call site that hands the
/// sentence to the rule engine as a fact (`{device.detail}`) instead of building
/// the Decision itself.
pub(super) fn confined_ask_reason<S: AsRef<str>>(
    action: &str,
    root: &str,
    targets: &[S],
) -> String {
    format!(
        "{action} is confined to {root} — a safe root for this session (its project tree, its \
worktree, or a temp dir), and every target ({}) resolved to a real path strictly inside it, \
symlinks included. The blast radius is bounded, so this is a question rather than a refusal: \
approve it if that is the tree you meant.",
        targets
            .iter()
            .map(|t| t.as_ref())
            .collect::<Vec<&str>>()
            .join(" ")
    )
}
