//! Main-tree rule (backlog baa5a2c4; CLAUDE.md §8): from inside a linked
//! worktree, a delete/write whose PHYSICAL target (symlinks and `..` resolved
//! by the session's injected resolver) lies in the main checkout is refused.
//! The own worktree and the other linked worktrees are not the main checkout
//! (user ruling 2026-11-30: removing another session's worktree stays allowed).
//!
//! A refusal for an existing untracked file, or a directory holding one, additionally carries
//! [`UNRECOVERABLE_MARK`]; only those are kept as Deny by the mission filter
//! (ruling 2026-12-15: tracked files are recoverable from history, untracked are not).
//! Writers the engine does not model (`tar -x` into main, `vim -es -c ...` on a main operand, and
//! `sort -o`/`patch`/`rsync`/`gcp`/`curl -o` onto an untracked main file; ruling 2026-12-15, backlog
//! b5cf75f6) are refused the same way by `detect::main_writer`, with the same mark.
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
    // A main checkout whose git dir lives elsewhere (`git init --separate-git-dir`) is
    // listed by `git worktree list` under its GIT DIR, so the files are not under `main`:
    // recognise the working tree by the `.git` file that points back at that git dir.
    let sep_root = separate_main_root(main, &real);
    if (inside(main) || sep_root.is_some()) && !inside(own) && !others.iter().any(|o| inside(o)) {
        let mut why = format!(
            "{operand} resolves to {real}, inside the main checkout {main}; from a linked worktree the main tree is not yours to delete or write (CLAUDE.md §8)"
        );
        if unrecoverable_in_main(sep_root.as_deref().unwrap_or(main), &real) {
            why.push(' ');
            why.push_str(UNRECOVERABLE_MARK);
        }
        return Some(why);
    }
    None
}

/// The working-tree root above `real` whose `.git` file (`gitdir: P`) names exactly the
/// git dir `main` (a checkout made with `--separate-git-dir`: `git worktree list` gives
/// that git dir as the main entry). A linked worktree's `.git` file names
/// `<gitdir>/worktrees/<name>`, not the git dir itself, so it never matches. `None` when
/// `main` is an ordinary working tree or nothing matches. A `.git` file that cannot be
/// read, parsed or resolved is undetermined and resolves to the restrictive side: its
/// directory is taken to be the main working tree (`Some`).
fn separate_main_root(main: &str, real: &str) -> Option<String> {
    use harness_core::verdict::Determination;
    let mut dir = std::path::Path::new(real).parent();
    while let Some(d) = dir {
        let dot_git = d.join(".git");
        if dot_git.is_file() {
            let here = Some(d.to_string_lossy().into_owned());
            let text = match harness_core::boundary::read_to_string(&dot_git) {
                Determination::Known(Some(t)) => t,
                _ => return here,
            };
            let Some(target) = text.trim().strip_prefix("gitdir:").map(str::trim) else {
                return here;
            };
            let p = std::path::Path::new(target);
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                d.join(p)
            };
            let Ok(canon) = std::fs::canonicalize(abs) else {
                return here;
            };
            return if canon.to_str() == Some(main) {
                here
            } else {
                None
            };
        }
        if dot_git.exists() {
            return None;
        }
        dir = d.parent();
    }
    None
}

/// Appended to a refusal whose target is an existing file of the main checkout that
/// git does not track, or a directory holding such a file (or whose tracking cannot be
/// determined): deleting or overwriting it cannot be undone from history (user
/// ruling 2026-12-15, backlog 9eda96c3). The mission filter keeps exactly the
/// refusals that carry this mark; a refusal for a tracked file or a directory of
/// tracked files only (recoverable from history) or a missing path stays unmarked.
pub const UNRECOVERABLE_MARK: &str = "[unrecoverable: untracked file of the main tree]";

/// True when deleting or overwriting `real` (canonical, inside `main`) cannot be undone
/// from history. A non-directory entry: `git ls-files --error-unmatch` exit 0 = tracked
/// (false), anything else = untracked or undetermined (true). A directory: true when
/// `git ls-files --others` lists anything under it (ignored files included), or git
/// does not answer; a directory of tracked files only is false. A missing path is
/// false. Every undetermined outcome (spawn failure, signal, non-zero exit of
/// `--others`, unreadable metadata) resolves to the restrictive side (true).
fn unrecoverable_in_main(main: &str, real: &str) -> bool {
    use harness_core::verdict::Determination;
    let is_dir = match std::fs::symlink_metadata(real) {
        Ok(m) => m.is_dir(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd)
        .arg("-C")
        .arg(main)
        .arg("ls-files");
    if is_dir {
        cmd.args(["--others", "--"]).arg(real);
    } else {
        cmd.args(["--error-unmatch", "--"]).arg(real);
    }
    match harness_core::boundary::run(&mut cmd) {
        Determination::Known(o) if is_dir => match o.stdout_on_success() {
            Determination::Known(listed) => !listed.trim().is_empty(),
            Determination::Undetermined(_) => true,
        },
        Determination::Known(o) => o.code() != 0,
        Determination::Undetermined(_) => true,
    }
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
