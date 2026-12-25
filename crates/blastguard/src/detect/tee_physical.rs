//! Where a `tee ../x` really lands after `cd` into a symlinked dir (backlog
//! 603d7111, fde spec `fde-603d7111`). The kernel resolves `..` in a file
//! argument on the PHYSICAL directory, while the tracked cwd keeps the logical
//! spelling `cd` was given, so [`super::super::ast::eval`]'s `real_join` leaves
//! such a target undetermined. Only `tee`'s placement reads this; the shared
//! join and the redirect rules are unchanged.
//!
//! A target is rewritten to its physical path only when the line cannot have
//! changed a symlink before `tee` runs
//! ([`line_keeps_links`](super::super::ast::targets::line_keeps_links)):
//! the filesystem read here is the one before the line runs. Everything that
//! cannot be established leaves the target as it was.

use std::path::{Component, Path};

use super::super::ast::targets::{line_keeps_links, tied_b1_targets, TiedTarget};
use super::super::ast::Value;

/// [`tied_b1_targets`] of `tee`, with each `..` target after a `cd` through a
/// symlink replaced by the absolute path the kernel reaches.
pub(super) fn tee_targets(rest: &[&str]) -> Option<Vec<TiedTarget>> {
    let mut tied = tied_b1_targets("tee", rest)?;
    if line_keeps_links() {
        for t in &mut tied {
            if let Some(real) = physical_target(&t.target, &t.cwd) {
                t.target = Value::Literal(real);
            }
        }
    }
    Some(tied)
}

/// The physical path of a relative `target` with a `..` at the literal `cwd`,
/// when `cwd` goes through a symlink; `None` = not established (or nothing to
/// change), and the caller keeps the target as written. The final component is
/// not followed (the judges follow a leaf symlink themselves).
fn physical_target(target: &Value, cwd: &Value) -> Option<String> {
    let (Value::Literal(rel), Value::Literal(base)) = (target, cwd) else {
        return None;
    };
    if rel.starts_with('/') || rel.ends_with('/') || !rel.split('/').any(|c| c == "..") {
        return None;
    }
    if crate::detect::has_glob_meta(rel) || !base.starts_with('/') {
        return None;
    }
    // `/proc/self/...` names a different directory for this process than for
    // the shell.
    let per_process = |p: &Path| p.starts_with("/proc") || p.starts_with("/dev");
    let base = Path::new(base);
    let real_base = std::fs::canonicalize(base).ok()?;
    if per_process(base) || per_process(&real_base) || real_base.as_os_str() == base.as_os_str() {
        return None;
    }
    let rel = Path::new(rel);
    let Some(Component::Normal(leaf)) = rel.components().next_back() else {
        return None;
    };
    // `canonicalize` follows each symlink before applying the `..` after it, as
    // the kernel does, and fails where the kernel would (missing / not a dir).
    let dir = std::fs::canonicalize(real_base.join(rel.parent()?)).ok()?;
    if per_process(&dir) || !dir.is_dir() {
        return None;
    }
    dir.join(leaf).to_str().map(str::to_string)
}
