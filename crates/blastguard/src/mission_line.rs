//! The commands of one line with the directory each runs in, for the main-checkout rules of
//! [`crate::mission`] (docs/specs/blastguard-policy.md section 0: protect the system and the main
//! checkout; whatever is plainly inside a linked worktree is harmless).
//!
//! The rules used to read the whole line as one command run in the payload cwd, which ignored
//! `cd` / `pushd` / `env -C` / `sh -c`. Here every simple command is judged in its own directory
//! ([`crate::protected_write::commands_with_dirs`]). Nothing is weakened by omission: when the
//! listing cannot be trusted ([`needs_whole`]) the whole line is ALSO judged against the payload
//! cwd, exactly as before.

use crate::protected_write::{commands_with_dirs, DirCmd};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

struct LCmd {
    /// The words of the command joined by one space (it starts at `git` / `rm` for those).
    text: String,
    words: Vec<String>,
    /// Where it may run: the canonical directory, or (not determined, not existing) the payload
    /// cwd, the nearest existing ancestor and every directory the line visits.
    dirs: Vec<Option<String>>,
}

struct Parsed {
    cmds: Vec<LCmd>,
    /// Also judge the whole line against the payload cwd.
    fallback: bool,
}

pub struct LineCtx {
    whole: String,
    pub(crate) payload: Option<String>,
    cell: OnceCell<Parsed>,
}

fn canon(d: &str) -> Option<String> {
    std::fs::canonicalize(d)
        .ok()
        .map(|p| p.display().to_string())
}

fn dir_candidates(dir: Option<&str>, payload: Option<&str>) -> Vec<Option<String>> {
    let payload = payload.map(str::to_string);
    let Some(d) = dir.filter(|d| d.starts_with('/')) else {
        return vec![payload];
    };
    if let Some(c) = canon(d) {
        return vec![Some(c)];
    }
    // The directory does not exist (a failed `cd` leaves the command where it was) or cannot be
    // read: judge it at the payload cwd and at its nearest existing ancestor.
    let mut v = vec![payload];
    if let Some(c) = Path::new(d)
        .ancestors()
        .skip(1)
        .find_map(|a| canon(&a.display().to_string()))
    {
        v.push(Some(c));
    }
    v
}

/// The last component of a command word with its quotes trimmed.
fn base_word(w: &str) -> &str {
    let w = w.trim_matches(['\'', '"']);
    w.rsplit('/').next().unwrap_or(w)
}

fn is_git_or_rm(w: &str) -> bool {
    matches!(base_word(w), "git" | "rm")
}

/// Must the whole line ALSO be judged against the payload cwd?
fn needs_whole(whole: &str, listed: Option<&[DirCmd]>) -> bool {
    let Some(listed) = listed else { return true };
    let lower = whole.to_ascii_lowercase();
    // groups lose their scope in the flat list; repository redirection; a `..` may follow a
    // symlink (the directory tracking is lexical)
    if whole.contains(['(', '\\', '`'])
        || whole.contains("..")
        || whole.contains("GIT_")
        || lower.contains("--git-dir")
        || lower.contains("--work-tree")
        || lower.contains("core.worktree")
    {
        return true;
    }
    // a `cd` that may not run, or that runs in a subshell: pipes, `||`, `&`, and `a && cd d; b`
    let rest = whole
        .replace("&&", " ")
        .replace(">&", " ")
        .replace("&>", " ");
    if whole.contains('|')
        || rest.contains('&')
        || (whole.contains("&&") && whole.contains([';', '\n']))
    {
        return true;
    }
    if listed
        .iter()
        .any(|c| c.words.iter().any(|w| w.contains(char::is_whitespace)))
    {
        return true;
    }
    // more `git` / `rm` words than commands listed (find -exec, xargs, eval ...)
    let mut mentioned = 0;
    for tok in whole.split(|c: char| !(c.is_alphanumeric() || "_./-+".contains(c))) {
        if matches!(base_word(tok), "find" | "xargs" | "eval") {
            return true;
        }
        if is_git_or_rm(tok) {
            mentioned += 1;
        }
    }
    let accounted = listed
        .iter()
        .filter(|c| c.words.first().is_some_and(|w| is_git_or_rm(w)))
        .count();
    mentioned > accounted
}

impl LineCtx {
    pub fn new(whole: &str, payload: &str) -> LineCtx {
        LineCtx {
            whole: whole.to_string(),
            payload: Some(payload.to_string()).filter(|p| !p.is_empty()),
            cell: OnceCell::new(),
        }
    }

    fn parsed(&self) -> &Parsed {
        self.cell.get_or_init(|| {
            let listed = commands_with_dirs(&self.whole, self.payload.as_deref());
            let fallback = needs_whole(&self.whole, listed.as_deref());
            let mut cmds = Vec::new();
            let listed = listed.unwrap_or_default();
            let visited: Vec<String> = listed
                .iter()
                .filter_map(|c| c.dir.as_deref().and_then(canon))
                .collect();
            for c in &listed {
                let mut words = c.words.clone();
                if let Some(w0) = words.first_mut().filter(|w| is_git_or_rm(w)) {
                    *w0 = base_word(w0).to_string();
                }
                let mut dirs = dir_candidates(c.dir.as_deref(), self.payload.as_deref());
                if c.dir.is_none() {
                    // tracking lost (`cd -`, `popd`, `cd "$X"`): it may be any place visited
                    dirs.extend(visited.iter().cloned().map(Some));
                }
                cmds.push(LCmd {
                    text: words.join(" "),
                    words,
                    dirs,
                });
            }
            Parsed { cmds, fallback }
        })
    }

    fn relevant(&self) -> bool {
        self.whole.contains("git") || self.whole.contains("rm")
    }

    /// Does `per` hold for a command in one of its directories, or (fallback) `whole` for the
    /// whole line at the payload cwd?
    pub(crate) fn any(
        &self,
        per: impl Fn(&str, Option<&str>) -> bool,
        whole: impl Fn(&str, Option<&str>) -> bool,
    ) -> bool {
        if !self.relevant() {
            return false;
        }
        let p = self.parsed();
        p.cmds
            .iter()
            .any(|c| c.dirs.iter().any(|d| per(&c.text, d.as_deref())))
            || (p.fallback && whole(&self.whole, self.payload.as_deref()))
    }
}

/// `git clean|reset|checkout|restore|switch ...` (the subcommands that rewrite a work tree).
pub(crate) fn git_sub_is_tree_command(text: &str) -> bool {
    let w: Vec<&str> = text.split_whitespace().collect();
    if w.first() != Some(&"git") {
        return false;
    }
    let mut i = 1;
    while i < w.len() {
        match w[i] {
            "-C" | "-c" => i += 2,
            x if x.starts_with('-') => i += 1,
            _ => break,
        }
    }
    matches!(
        w.get(i).copied(),
        Some("clean" | "reset" | "checkout" | "restore" | "switch")
    )
}

/// The root of the linked worktree that holds `dir` (the nearest enclosing `.git` is a FILE
/// `gitdir: .../worktrees/<name>`; a submodule's is not one).
fn linked_worktree_root(dir: &Path) -> Option<PathBuf> {
    for d in dir.ancestors() {
        let g = d.join(".git");
        let Ok(m) = std::fs::symlink_metadata(&g) else {
            continue;
        };
        if !m.is_file() {
            return None;
        }
        // unreadable is not a linked worktree
        let harness_core::verdict::Determination::Known(Some(text)) =
            harness_core::boundary::read_to_string(&g)
        else {
            return None;
        };
        let target = text.trim().strip_prefix("gitdir:")?;
        return (target.contains("/worktrees/") && !target.contains("/modules/"))
            .then(|| d.to_path_buf());
    }
    None
}

fn first_word(c: &LCmd) -> &str {
    c.words.first().map_or("", String::as_str)
}

/// The operands of an `rm` command (`rm` first).
fn rm_operands(words: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut flags = true;
    for w in &words[1..] {
        if flags && w == "--" {
            flags = false;
        } else if !(flags && w.starts_with('-') && w.len() > 1) {
            out.push(w.as_str());
        }
    }
    out
}

/// Every operand of the `rm` is determined and strictly inside a linked worktree, in each place
/// the command may run.
fn rm_inside_linked_worktree(c: &LCmd) -> bool {
    let ops = rm_operands(&c.words);
    c.dirs.iter().all(|dir| {
        ops.iter().all(|op| {
            if op.contains(['$', '*', '?', '[', '{', '~', '`']) {
                return false;
            }
            let p = Path::new(op);
            let full = if p.is_absolute() {
                p.to_path_buf()
            } else {
                match dir {
                    Some(d) => Path::new(d).join(p),
                    None => return false,
                }
            };
            let Some(name) = full.file_name() else {
                return false;
            };
            if name == ".git" || name == ".." || name == "." {
                return false;
            }
            // `rm -rf link/` on a symlink may reach what it points at
            if op.ends_with('/')
                && std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink())
            {
                return false;
            }
            let Some(parent) = full.parent().and_then(|p| std::fs::canonicalize(p).ok()) else {
                return false;
            };
            linked_worktree_root(&parent).is_some()
        })
    })
}

/// `git [-C DIR]... SUB ...` with no other option before SUB, and the directory it acts in
/// (each candidate) is inside a linked worktree.
fn git_inside_linked_worktree(c: &LCmd) -> bool {
    // only `-C DIR` pairs before the subcommand: `-c core.worktree=..` and the like are not plain
    let mut i = 1;
    while i < c.words.len() {
        match c.words[i].as_str() {
            "-C" => i += 2,
            x if x.starts_with('-') => return false,
            _ => break,
        }
    }
    // every `-C` is folded in order: `-C a -C b` is a/b
    let mut ds: Vec<String> = Vec::new();
    for dir in &c.dirs {
        let Some(mut cur) = dir.clone() else {
            return false;
        };
        let mut j = 1;
        while c.words.get(j).is_some_and(|w| w == "-C") {
            let Some(d) = c.words.get(j + 1) else {
                return false;
            };
            cur = if d.starts_with('/') {
                d.clone()
            } else {
                format!("{cur}/{d}")
            };
            j += 2;
        }
        ds.push(cur);
    }
    ds.iter().all(|d| {
        std::fs::canonicalize(d)
            .ok()
            .is_some_and(|p| linked_worktree_root(&p).is_some())
    })
}

/// A Deny that [`crate::mission`] drops because the line only touches a linked worktree (user
/// ruling 2026-12-11: anything plainly inside a linked worktree is harmless):
///  - a recursive `rm` of a directory holding protected paths, when every `rm` of the line
///    names only determined operands strictly inside a linked worktree;
///  - the `ast-deny-target` Deny of a git command writing the work tree's own gate files, when
///    every command of the line is `cd` / `pushd` or a plain git command run in a linked
///    worktree.
///
/// Never when the listing needs the whole-line fallback.
pub(crate) fn inside_linked_worktree_only(reason: &str, ids: &[String], line: &LineCtx) -> bool {
    let rm_reason = (reason.starts_with("recursive rm ") || reason.starts_with("rm -d "))
        && crate::rule_id::rule_id(reason) == "protected-tree-destroy"
        && ids.iter().all(|i| {
            matches!(
                i.as_str(),
                "protected-tree" | "rm-protected-tree" | "harm-mark-other-target"
            )
        });
    let git_reason = !ids.is_empty() && ids.iter().all(|i| i == "ast-deny-target");
    if !rm_reason && !git_reason {
        return false;
    }
    let p = line.parsed();
    if p.fallback || p.cmds.is_empty() {
        return false;
    }
    if rm_reason {
        let rms: Vec<&LCmd> = p.cmds.iter().filter(|c| first_word(c) == "rm").collect();
        return !rms.is_empty() && rms.iter().all(|c| rm_inside_linked_worktree(c));
    }
    let mut gits = 0;
    for c in &p.cmds {
        match first_word(c) {
            "cd" | "pushd" => {}
            "git" => {
                if !git_inside_linked_worktree(c) {
                    return false;
                }
                gits += 1;
            }
            _ => return false,
        }
    }
    gits > 0
}
