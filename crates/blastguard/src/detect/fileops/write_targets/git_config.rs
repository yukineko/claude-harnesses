//! A static read of the git configuration a command line does not show
//! (backlog 5c848034, badf720d): the aliases, remote URLs and `core.worktree`
//! git would resolve from every config source it reads.
//!
//! `git mf b o` with `alias.mf = merge-file ~/.claude/settings.json` in the repo
//! config writes a protected file while the command line names nothing
//! protected, `git push bk main` pushes to whatever `remote.bk.url` says, and
//! `core.worktree = ~/.claude` in the repo config makes a plain `git rm -f`
//! delete from `~/.claude`. All of it is resolved here from the files
//! themselves (no git subprocess).
//!
//! The sources are the ones git reads, in git's order (later wins): the system
//! config, the XDG config (`$XDG_CONFIG_HOME/git/config`, else
//! `~/.config/git/config`), `~/.gitconfig`, the repository config (and the
//! common dir's, for a linked worktree), `config.worktree`, and every file one
//! of them pulls in with `include.path` / `includeIf.<cond>.path`. An
//! `includeIf` condition is NOT evaluated: the file is read as if it applied,
//! so an alias it defines is seen (a wrongly seen alias can only add a verdict
//! for a verb that is not a builtin; an unseen one is a hole).
//!
//! A source that exists but cannot be read, or an include that cannot be
//! placed, is recorded in [`GitConfig::unreadable`]: the caller must not take
//! "no alias found" as "not an alias" while that list is non-empty. A file that
//! is simply absent contributes nothing, as in git.

use std::path::{Path, PathBuf};

use harness_core::boundary;
use harness_core::verdict::Determination;

use crate::detect::protected_call::operand::decoded;

/// Git stops following includes at this depth.
const MAX_INCLUDE_DEPTH: usize = 10;

/// System config files git may read (`$(prefix)/etc/gitconfig`) on the
/// machines this runs on.
const SYSTEM_CONFIGS: &[&str] = &[
    "/etc/gitconfig",
    "/usr/local/etc/gitconfig",
    "/opt/homebrew/etc/gitconfig",
    "/Library/Developer/CommandLineTools/usr/etc/gitconfig",
];

/// What the config files say about aliases, remotes and the work tree.
#[derive(Default)]
pub(super) struct GitConfig {
    /// `(alias name lowercased, value)`, in file order (later wins).
    pub aliases: Vec<(String, String)>,
    /// `(remote name, url or pushurl)`.
    pub remotes: Vec<(String, String)>,
    /// `core.worktree` values, in file order; a relative one from the
    /// repository config is already joined onto its git dir.
    pub core_worktrees: Vec<String>,
    /// Sources that exist but could not be read or placed (why, one each).
    pub unreadable: Vec<String>,
}

impl GitConfig {
    /// The URLs configured for remote `name`.
    pub(super) fn urls_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.remotes
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, u)| u.as_str())
    }
}

/// The environment words (`HOME=X`, `XDG_CONFIG_HOME=X`) that move where git
/// looks for the user config.
#[derive(Default)]
struct Locations {
    home: Option<String>,
    xdg: Option<String>,
    unplaced: Vec<String>,
}

fn locations(env: &[&str]) -> Locations {
    let mut out = Locations::default();
    let process = |name: &str| std::env::var(name).ok().filter(|v| v.starts_with('/'));
    out.home = process("HOME");
    out.xdg = process("XDG_CONFIG_HOME");
    for w in env {
        let Some((name, value)) = w.split_once('=') else {
            continue;
        };
        let slot = match name {
            "HOME" => &mut out.home,
            "XDG_CONFIG_HOME" => &mut out.xdg,
            _ => continue,
        };
        let value = decoded(value);
        if value.starts_with('/') && !value.contains(['$', '`']) {
            *slot = Some(value);
        } else {
            out.unplaced.push(format!(
                "{name}={value} is not a literal absolute path, so the config git reads from it is unknown"
            ));
        }
    }
    out
}

/// The config of the repository git runs in (`git_dir` when `--git-dir` /
/// `GIT_DIR` names it, else discovered upward from `cwd`) and the user's and
/// system's. `env` are the words before the command (`HOME=X git …`).
pub(super) fn read(cwd: Option<&str>, git_dir: Option<&str>, env: &[&str]) -> GitConfig {
    let mut out = GitConfig::default();
    let loc = locations(env);
    out.unreadable.extend(loc.unplaced.iter().cloned());
    let home = loc.home.as_deref();
    for p in SYSTEM_CONFIGS {
        load(Path::new(p), home, &mut out, 0);
    }
    match (&loc.xdg, home) {
        (Some(x), _) => load(&Path::new(x).join("git/config"), home, &mut out, 0),
        (None, Some(h)) => load(&Path::new(h).join(".config/git/config"), home, &mut out, 0),
        (None, None) => {}
    }
    if let Some(h) = home {
        load(&Path::new(h).join(".gitconfig"), home, &mut out, 0);
    }
    let dir = match (git_dir, cwd) {
        (Some(g), _) => resolve_git_dir(&absolute(g, cwd)),
        (None, Some(c)) => discover(Path::new(c)),
        (None, None) => None,
    };
    if let Some(d) = dir {
        let mut dirs = vec![d.clone()];
        // A linked worktree's git dir keeps only its own files; the shared
        // config is in the common dir.
        match read_text(&d.join("commondir")) {
            Ok(Some(common)) => dirs.push(d.join(common.trim())),
            Ok(None) => {}
            Err(why) => out.unreadable.push(why),
        }
        for gd in dirs.iter().rev() {
            let before = out.core_worktrees.len();
            load(&gd.join("config"), home, &mut out, 0);
            // `core.worktree` in a repository config is relative to its git dir.
            for w in &mut out.core_worktrees[before..] {
                if !w.starts_with('/') && !w.starts_with('~') {
                    *w = gd.join(&*w).display().to_string();
                }
            }
        }
        load(&d.join("config.worktree"), home, &mut out, 0);
    }
    out
}

fn absolute(p: &str, cwd: Option<&str>) -> PathBuf {
    let p = Path::new(p);
    match cwd {
        Some(c) if p.is_relative() => Path::new(c).join(p),
        _ => p.to_path_buf(),
    }
}

/// `p` itself when it is a git dir, or the target of a `.git` file.
fn resolve_git_dir(p: &Path) -> Option<PathBuf> {
    if p.join("config").is_file() {
        return Some(p.to_path_buf());
    }
    let text = match boundary::read_to_string(p) {
        Determination::Known(Some(t)) => t,
        _ => return None,
    };
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    Some(absolute(target, p.parent().and_then(|d| d.to_str())))
}

/// The git dir of the repository containing `start`, searching upward.
fn discover(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(|d| {
        let dot = d.join(".git");
        if dot.is_dir() {
            Some(dot)
        } else if dot.is_file() {
            resolve_git_dir(&dot)
        } else {
            None
        }
    })
}

/// A file's text through the shared boundary reader: `Ok(None)` is absent (git
/// ignores it too), `Err` is why an existing file could not be read — the
/// caller records it in `unreadable`.
fn read_text(path: &Path) -> Result<Option<String>, String> {
    match boundary::read_to_string(path) {
        Determination::Known(text) => Ok(text),
        Determination::Undetermined(why) => {
            Err(format!("{} could not be read ({why})", path.display()))
        }
    }
}

/// Read one config file and, recursively, the files it includes.
fn load(path: &Path, home: Option<&str>, out: &mut GitConfig, depth: usize) {
    let text = match read_text(path) {
        Ok(Some(text)) => text,
        Ok(None) => return,
        Err(why) => {
            out.unreadable.push(why);
            return;
        }
    };
    for inc in parse(&text, out) {
        let placed = if let Some(rest) = inc.strip_prefix("~/") {
            home.map(|h| Path::new(h).join(rest))
        } else if inc.starts_with('~') || inc.contains(['$', '`']) {
            None
        } else if inc.starts_with('/') {
            Some(PathBuf::from(&inc))
        } else {
            path.parent().map(|d| d.join(&inc))
        };
        match placed {
            None => out.unreadable.push(format!(
                "the include `{inc}` in {} cannot be placed",
                path.display()
            )),
            Some(_) if depth + 1 >= MAX_INCLUDE_DEPTH => out.unreadable.push(format!(
                "the includes under {} nest deeper than git follows",
                path.display()
            )),
            Some(p) => load(&p, home, out, depth + 1),
        }
    }
}

/// Read `[alias]`, `[remote "NAME"]` and `[core] worktree` entries from config
/// text into `out`; the include paths (`[include]` / `[includeIf "…"]`
/// `path = …`) are returned for the caller to follow.
pub(super) fn parse(text: &str, out: &mut GitConfig) -> Vec<String> {
    enum Section {
        Alias,
        Remote(String),
        Core,
        Include,
        Other,
    }
    let mut section = Section::Other;
    let mut includes = Vec::new();
    for line in text.lines() {
        let mut line = line.trim();
        if let Some(head) = line.strip_prefix('[') {
            let (head, rest) = head.split_once(']').unwrap_or((head, ""));
            let (name, sub) = match head.split_once(char::is_whitespace) {
                Some((n, s)) => (n, Some(s.trim().trim_matches('"').to_string())),
                None => (head, None),
            };
            section = match (name.to_ascii_lowercase().as_str(), sub) {
                ("alias", None) => Section::Alias,
                ("remote", Some(s)) => Section::Remote(s),
                ("core", None) => Section::Core,
                ("include" | "includeif", _) => Section::Include,
                _ => Section::Other,
            };
            // `[alias] hh = reset --hard` on one line.
            line = rest.trim();
        }
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), unquote_value(value.trim()));
        match &section {
            Section::Alias => out.aliases.push((key, value)),
            Section::Remote(name) if key == "url" || key == "pushurl" => {
                out.remotes.push((name.clone(), value))
            }
            Section::Core if key == "worktree" => out.core_worktrees.push(value),
            Section::Include if key == "path" => includes.push(value),
            _ => {}
        }
    }
    includes
}

/// A config value: a surrounding pair of `"` is removed and `\"` / `\\`
/// unescaped.
fn unquote_value(v: &str) -> String {
    let inner = v
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(v);
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(e @ ('"' | '\\')) => out.push(e),
                Some(e) => {
                    out.push('\\');
                    out.push(e);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
