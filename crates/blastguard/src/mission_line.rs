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
use harness_core::verdict::Determination;
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

struct LCmd {
    /// The words of the command joined by one space (it starts at `git` / `rm` for those).
    text: String,
    /// Where it may run: the canonical directory, or (not determined, not existing) the payload
    /// cwd, the nearest existing ancestor and every directory the line visits.
    dirs: Vec<Option<String>>,
}

struct Parsed {
    cmds: Vec<LCmd>,
    /// Also judge the whole line against the payload cwd.
    fallback: bool,
    /// The listing cannot be trusted at all (see [`untrusted`]).
    untrusted: bool,
}

pub struct LineCtx {
    whole: String,
    pub(crate) payload: Option<String>,
    cell: OnceCell<Parsed>,
    proven: OnceCell<bool>,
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

/// The listing of the line cannot be trusted at all: unreadable, a group, a `..` (the directory
/// tracking is lexical and a symlink may precede it), more `git` / `rm` words than commands
/// listed (find -exec, xargs, eval ...).
fn untrusted(whole: &str, listed: Option<&[DirCmd]>) -> bool {
    let Some(listed) = listed else { return true };
    if whole.contains(['(', '\\', '`']) || whole.contains("..") {
        return true;
    }
    if listed
        .iter()
        .any(|c| c.words.iter().any(|w| w.contains(char::is_whitespace)))
    {
        return true;
    }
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

/// Must the whole line ALSO be judged against the payload cwd (on top of [`untrusted`])?
/// Repository redirection, and a `cd` that may not run or runs in a subshell: pipes, `||`, `&`,
/// and `a && cd d; b`.
fn needs_whole(whole: &str) -> bool {
    let lower = whole.to_ascii_lowercase();
    if whole.contains("GIT_")
        || lower.contains("--git-dir")
        || lower.contains("--work-tree")
        || lower.contains("core.worktree")
    {
        return true;
    }
    let rest = whole
        .replace("&&", " ")
        .replace(">&", " ")
        .replace("&>", " ");
    whole.contains('|')
        || rest.contains('&')
        || (whole.contains("&&") && whole.contains([';', '\n']))
}

impl LineCtx {
    pub fn new(whole: &str, payload: &str) -> LineCtx {
        LineCtx {
            whole: whole.to_string(),
            payload: Some(payload.to_string()).filter(|p| !p.is_empty()),
            cell: OnceCell::new(),
            proven: OnceCell::new(),
        }
    }

    fn parsed(&self) -> &Parsed {
        self.cell.get_or_init(|| {
            let listed = commands_with_dirs(&self.whole, self.payload.as_deref());
            let untrusted = untrusted(&self.whole, listed.as_deref());
            let fallback = untrusted || needs_whole(&self.whole);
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
                    dirs,
                });
            }
            Parsed {
                cmds,
                fallback,
                untrusted,
            }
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
            || (p.fallback && !self.proven() && whole(&self.whole, self.payload.as_deref()))
    }

    /// `f` on the commands of the line, for `git worktree remove`: only the operands of that one
    /// command are judged (`;` lines included). Whole-line (as before) only when the listing is
    /// [`untrusted`].
    pub(crate) fn any_remove(&self, f: impl Fn(&str, Option<&str>) -> bool) -> bool {
        if !self.whole.contains("worktree") {
            return false;
        }
        let p = self.parsed();
        if p.untrusted {
            return f(&self.whole, self.payload.as_deref());
        }
        p.cmds
            .iter()
            .any(|c| c.dirs.iter().any(|d| f(&c.text, d.as_deref())))
    }

    /// The line has a proven shape ([`proven_shape`]): everything it does is inside a linked
    /// worktree.
    pub(crate) fn proven(&self) -> bool {
        *self
            .proven
            .get_or_init(|| proven_shape(&self.whole, self.payload.as_deref()))
    }
}

/// `dir` (canonical) is inside a linked worktree that its main repository really registers:
/// the nearest enclosing `.git` is a FILE `gitdir: <main>/.git/worktrees/<name>`, that directory
/// exists and its `gitdir` file points back at this `.git`. A submodule's is not one.
fn registered_linked_worktree(dir: &Path) -> bool {
    for d in dir.ancestors() {
        let g = d.join(".git");
        let Ok(m) = std::fs::symlink_metadata(&g) else {
            continue;
        };
        if !m.is_file() {
            return false;
        }
        let Determination::Known(Some(text)) = harness_core::boundary::read_to_string(&g) else {
            return false;
        };
        let Some(target) = text.trim().strip_prefix("gitdir:") else {
            return false;
        };
        let target = Path::new(target.trim());
        let target = if target.is_absolute() {
            target.to_path_buf()
        } else {
            d.join(target)
        };
        let Ok(admin) = std::fs::canonicalize(&target) else {
            return false;
        };
        if admin.parent().and_then(Path::file_name) != Some("worktrees".as_ref())
            || admin.to_string_lossy().contains("/modules/")
        {
            return false;
        }
        let Determination::Known(Some(back)) =
            harness_core::boundary::read_to_string(&admin.join("gitdir"))
        else {
            return false;
        };
        return std::fs::canonicalize(back.trim()).is_ok_and(|b| b == d.join(".git"));
    }
    false
}

/// A word of a proven line: plain path / option characters only (no quote, `$`, glob, brace,
/// backslash, redirect, `;`, `#`, `!`). `~` and `=` may not start a word.
fn plain_word(w: &str) -> bool {
    !w.starts_with(['~', '=', '!'])
        && !w.contains("..")
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./,:@%+=-~".contains(c))
}

fn existing_abs_dir(w: &str) -> Option<PathBuf> {
    if !w.starts_with('/') {
        return None;
    }
    std::fs::canonicalize(w).ok().filter(|p| p.is_dir())
}

/// An `rm` operand that, canonicalized (parent), lands strictly inside a registered linked worktree.
fn rm_operand_inside(op: &str, dir: &Path) -> bool {
    let full = dir.join(op);
    let Some(name) = full.file_name() else {
        return false;
    };
    if name.eq_ignore_ascii_case(".git") {
        return false;
    }
    // `rm -rf link/` on a symlink may reach what it points at
    if op.ends_with('/')
        && std::fs::symlink_metadata(full.with_file_name(name))
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    full.parent()
        .and_then(|p| std::fs::canonicalize(p).ok())
        .is_some_and(|p| registered_linked_worktree(&p))
}

/// Words that redirect a git command's output or repository.
fn redirecting_git_word(w: &str) -> bool {
    ["output", "git-dir", "work-tree", "exec-path", "namespace"]
        .iter()
        .any(|k| w.contains(k))
}

/// The line has a PROVEN shape: only then is a base Deny of a main-checkout / protected-tree
/// rule given up ([`crate::mission`]). Every other line is judged exactly as the base does.
///
/// 1. Commands joined only by `&&` (a pipe only into head / tail / cat / grep / wc, never from
///    `cd`); no `;`, newline, `||`, lone `&`, group, brace, backtick, `$`, backslash, glob,
///    quote, keyword, assignment or redirect except `2>&1` / `2>/dev/null`; no `..`.
/// 2. Each command is `cd ABS_DIR` (an existing directory), ls / pwd / echo / true, `rm`, or
///    `git [-C ABS_DIR] SUB` with SUB one of status, log, diff, show, branch, reset, clean,
///    checkout, restore, switch, `worktree remove`, and no other option before it.
/// 3. Every `rm` operand and every git that rewrites a work tree lands, canonicalized, strictly
///    inside a registered linked worktree. After a command that can rewrite the tree (a git
///    discard, `worktree remove`) no `cd`, `rm` or `git -C` follows (the checked paths may have
///    changed), and nothing rewrites after a `worktree remove`.
fn proven_shape(whole: &str, payload: Option<&str>) -> bool {
    // A line break ends a command, so it must not be read as a word separator below.
    let whole = whole.trim();
    if whole
        .chars()
        .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
    {
        return false;
    }
    let Some(mut dir) = payload.and_then(existing_abs_dir) else {
        return false;
    };
    let (mut rewrote, mut removed) = (false, false);
    for seg in whole.split("&&") {
        let stages: Vec<&str> = seg.split('|').collect();
        for (i, stage) in stages.iter().enumerate() {
            let toks: Vec<&str> = stage
                .split_whitespace()
                .filter(|t| !matches!(*t, "2>&1" | "2>/dev/null"))
                .collect();
            if toks.is_empty() || !toks.iter().all(|t| plain_word(t)) {
                return false;
            }
            if i > 0 {
                if !matches!(toks[0], "head" | "tail" | "cat" | "grep" | "wc") {
                    return false;
                }
                continue;
            }
            match toks[0] {
                "cd" => {
                    if stages.len() > 1 || rewrote || toks.len() != 2 {
                        return false;
                    }
                    let Some(d) = existing_abs_dir(toks[1]) else {
                        return false;
                    };
                    dir = d;
                }
                "ls" | "pwd" | "echo" | "true" => {}
                "rm" => {
                    let mut flags = true;
                    let mut ops = 0;
                    for t in &toks[1..] {
                        if flags && *t == "--" {
                            flags = false;
                        } else if !(flags && t.starts_with('-')) {
                            ops += 1;
                            if rewrote || !rm_operand_inside(t, &dir) {
                                return false;
                            }
                        }
                    }
                    if ops == 0 {
                        return false;
                    }
                }
                "git" => {
                    let mut at = dir.clone();
                    let mut i = 1;
                    if toks.get(1) == Some(&"-C") {
                        let Some(d) = toks.get(2).and_then(|d| existing_abs_dir(d)) else {
                            return false;
                        };
                        if rewrote {
                            return false;
                        }
                        at = d;
                        i = 3;
                    }
                    let Some(sub) = toks.get(i) else {
                        return false;
                    };
                    if toks[i..].iter().any(|t| redirecting_git_word(t)) {
                        return false;
                    }
                    match *sub {
                        "status" | "log" | "diff" | "show" | "branch" => {}
                        "reset" | "clean" | "checkout" | "restore" | "switch" => {
                            if removed || !registered_linked_worktree(&at) {
                                return false;
                            }
                            rewrote = true;
                        }
                        "worktree" if toks.get(i + 1) == Some(&"remove") => {
                            rewrote = true;
                            removed = true;
                        }
                        _ => return false,
                    }
                }
                _ => return false,
            }
        }
    }
    true
}
