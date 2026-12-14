//! Certain-`cd` tracking helpers split out of `detect.rs` (file-growth cap).
//!
//! A `cd /abs` or `pushd /abs` statement is tracked only when its target is a
//! directory we can enter now. Behind `||` the directory a later git command
//! runs in is one of several candidates (the original cwd when a `cd` failed,
//! or the directory of an earlier tracked `cd`); every candidate must be
//! resolved by the caller, and an unresolvable one stays undetermined.

use brush_parser::ast;
use std::path::{Path, PathBuf};

use super::literal;

/// `cd /literal/abs/path` or `pushd /literal/abs/path` as a whole pipeline
/// stage (no options, redirects, assignments or pipe): the directory it
/// changes to. `pushd <dir>` changes the cwd exactly as `cd <dir>` does.
pub(super) fn simple_abs_cd(p: &ast::Pipeline) -> Option<String> {
    if p.seq.len() != 1 || p.bang {
        return None;
    }
    let ast::Command::Simple(sc) = &p.seq[0] else {
        return None;
    };
    if sc.prefix.is_some() {
        return None;
    }
    let name = literal(&sc.word_or_name.as_ref()?.value)?;
    if name != "cd" && name != "pushd" {
        return None;
    }
    let items = &sc.suffix.as_ref()?.0;
    if items.len() != 1 {
        return None;
    }
    let ast::CommandPrefixOrSuffixItem::Word(w) = &items[0] else {
        return None;
    };
    let dir = literal(&w.value)?;
    dir.starts_with('/').then_some(dir)
}

/// `cd dir` will succeed: `dir` is an existing directory we can list now.
/// Any failure to establish that is "not certain" (restrictive side).
pub(super) fn cd_certain(dir: &str) -> bool {
    let p = Path::new(dir);
    p.is_dir() && std::fs::read_dir(p).is_ok()
}

/// The directories a git command runs in when the cwd is one of `alts`
/// instead of `cwd`: `dir` (the cwd plus `git -C`) re-rooted on each. A `dir`
/// that does not extend `cwd` (absolute `-C`) does not depend on the cwd.
///
/// An unresolved `dir` yields no alternatives here because the caller's own
/// head lookup of that same `Err` already makes the command undetermined.
pub(super) fn alt_dirs(
    dir: &Result<PathBuf, String>,
    cwd: &Path,
    alts: &[PathBuf],
) -> Vec<PathBuf> {
    let Ok(d) = dir else {
        return Vec::new();
    };
    let Ok(suffix) = d.strip_prefix(cwd) else {
        return Vec::new();
    };
    alts.iter().map(|a| a.join(suffix)).collect()
}
