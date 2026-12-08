//! Main-tree rule (backlog baa5a2c4; CLAUDE.md §8): from inside a linked
//! worktree, a delete/write whose PHYSICAL target (symlinks and `..` resolved
//! by the session's injected resolver) lies in the main checkout is refused.
//! The own worktree and the other linked worktrees are not the main checkout
//! (user ruling 2026-11-30: removing another session's worktree stays allowed).
//!
//! The fact about the session (where cwd sits relative to the main checkout)
//! is supplied only by the hook binary via [`set`], once per process; it
//! defaults to [`MainTreeFact::NotLinked`] (no rule) for library users.

use std::sync::OnceLock;

use crate::scope::SafeRoots;

/// cwd relative to the repository's main checkout (first entry of
/// `git worktree list --porcelain`); all paths canonical.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MainTreeFact {
    /// cwd is not in a linked worktree (main checkout itself, or no repo).
    #[default]
    NotLinked,
    /// cwd is in the linked worktree `own`; `others` are the other linked ones.
    Linked {
        main: String,
        own: String,
        others: Vec<String>,
        /// Canonical absolute git dir of the own worktree
        /// (`<main>/.git/worktrees/<name>`), from `git rev-parse
        /// --absolute-git-dir` run in cwd. `None` when it could not be
        /// determined or is not directly under `<main>/.git/worktrees/`: no
        /// exemption is then granted (restrictive side).
        own_admin: Option<String>,
    },
    /// The git facts could not be determined: refused.
    Undetermined,
}

static FACT: OnceLock<MainTreeFact> = OnceLock::new();

/// Record the session's fact (hook binary only; first call wins).
pub fn set(fact: MainTreeFact) {
    let _ = FACT.set(fact);
}

/// `Some(reason)` when `operand` (literal spelling, resolved against `cwd`)
/// physically lands in the main checkout. Spellings with shell expansion or
/// globs are left to the other rules (`None`); a literal that cannot be
/// resolved is refused.
///
/// `rm_only_admin_lock_exempt` is true only from the `rm` path: it enables the
/// own-admin-lock exception below. Write/Edit callers pass false and keep the
/// refusal.
pub(crate) fn refusal(
    scope: &SafeRoots,
    operand: &str,
    cwd: Option<&str>,
    rm_only_admin_lock_exempt: bool,
) -> Option<String> {
    let default = MainTreeFact::NotLinked;
    let (main, own, others, own_admin) = match FACT.get().unwrap_or(&default) {
        MainTreeFact::NotLinked => return None,
        MainTreeFact::Undetermined => {
            return Some(format!(
                "cannot determine the main checkout, so {operand} cannot be placed — refusing"
            ))
        }
        MainTreeFact::Linked {
            main,
            own,
            others,
            own_admin,
        } => (main, own, others, own_admin),
    };
    if operand.is_empty() || operand.chars().any(|c| "$`*?[]{}~\\\"'".contains(c)) {
        return None;
    }
    let abs = if operand.starts_with('/') {
        operand.to_string()
    } else {
        format!("{}/{operand}", cwd?)
    };
    // `rm` unlinks a symlink operand itself, it never follows it (ruling
    // 2026-12-08, backlog 363728fc): resolve the parent directory and keep the
    // final component by name. A trailing `/` or a `.`/`..` last component
    // addresses the target, so those are resolved whole.
    let resolved = if rm_only_admin_lock_exempt && !abs.ends_with('/') {
        match abs.rsplit_once('/') {
            Some((parent, last)) if !parent.is_empty() && !matches!(last, "." | "..") => scope
                .resolve(parent)
                .map(|p| format!("{}/{last}", p.trim_end_matches('/'))),
            _ => scope.resolve(&abs),
        }
    } else {
        scope.resolve(&abs)
    };
    let Some(real) = resolved else {
        return Some(format!("cannot resolve {operand} physically — refusing"));
    };
    let inside = |root: &str| real == root || real.starts_with(&format!("{root}/"));
    // Stated exception (backlog 7141fb2b, not a table row: it needs the
    // session-resolved own admin dir, a runtime fact): exactly the two stale
    // lock files `index.lock` / `HEAD.lock` directly inside the OWN worktree's
    // admin dir are git's storage for this worktree, not the main working tree.
    // Applies to `rm` only (`rm_only_admin_lock_exempt`); Write/Edit of these
    // files stay refused.
    // The admin dir itself, other worktrees' admin dirs and the rest of
    // `.git/` keep the refusal.
    if let Some(admin) = own_admin.as_ref().filter(|_| rm_only_admin_lock_exempt) {
        if real == format!("{admin}/index.lock") || real == format!("{admin}/HEAD.lock") {
            return None;
        }
    }
    if inside(main) && !inside(own) && !others.iter().any(|o| inside(o)) {
        return Some(format!(
            "{operand} resolves to {real}, inside the main checkout {main}; from a linked worktree the main tree is not yours to delete or write (CLAUDE.md §8)"
        ));
    }
    None
}

/// First refusal among the operands of an `rm` word list (options skipped).
pub(crate) fn rm_refusal(scope: &SafeRoots, rest: &[&str], cwd: Option<&str>) -> Option<String> {
    let mut after_dd = false;
    rest.iter().find_map(|w| {
        if !after_dd && *w == "--" {
            after_dd = true;
            return None;
        }
        if !after_dd && w.starts_with('-') {
            return None;
        }
        refusal(scope, w, cwd, true)
    })
}
