//! Deleting or moving away the main checkout (docs/specs/blastguard-policy.md section 0: protect
//! the system and the main checkout; everything else is Allow). Called from
//! [`crate::mission::apply`] on a command the filter resolved to Allow.
//!
//! One generic mechanism, driven by the data table `rules/main_delete.toml`: for each simple
//! command (seen through `timeout` / `env` / `sudo` / `xargs` ... wrappers, `&&` `;` `|`,
//! subshells and `sh -c`; the directory is tracked through `cd` / `env -C`), the table says which
//! operands the program deletes or moves away (`rm -r`, `find ... -delete`, `find ... -exec rm`,
//! `mv` sources, `xargs rm` fed by `echo` / `printf`). Each such operand that is determined is
//! resolved (`..` collapsed, symlinks followed) and is Deny when it
//!   * equals or contains a protected root: the home directory, or a main checkout found from the
//!     payload cwd or `CLAUDE_PROJECT_DIR` (a linked worktree is followed to its main checkout);
//!   * is itself a main checkout (its `.git` is a directory), except in a session scratchpad;
//!   * is an existing top-level entry of a main checkout other than build output (`target`, or
//!     anything git ignores). A `mv` of such an entry is Deny only for a directory moved out of
//!     the checkout; renaming a file inside it is Allow.
//!
//! Undeterminable operands (an unbound variable, a glob) are Allow, the policy's lean. What is
//! read and cannot be read is Deny: a `.git` that cannot be statted, or `git check-ignore` that
//! does not run to an answer, on an operand that is a candidate root.

use crate::detect::expand::{policy_commands, WordVal};
use crate::project_policy::{
    basename, hook_env, known, repo_roots, shell_c_script, views, MAX_SHELL_C_DEPTH,
};
use crate::protected_write::{after_cd, after_wrapper, resolve};
use harness_core::verdict::Determination;
use serde::Deserialize;
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const BUNDLED: &str = include_str!("../rules/main_delete.toml");
const GIT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Deserialize)]
struct Find {
    actions: Vec<String>,
    exec_flags: Vec<String>,
    exec_deleters: Vec<String>,
    narrowing: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Deleter {
    name: String,
    kind: String,
    #[serde(default)]
    recursive_flags: Vec<String>,
    #[serde(default)]
    value_flags: Vec<String>,
    #[serde(default)]
    target_flags: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Table {
    build_output: Vec<String>,
    feeders: Vec<String>,
    interpreters: Vec<String>,
    find: Find,
    deleter: Vec<Deleter>,
}

fn table() -> Option<&'static Table> {
    static T: OnceLock<Option<Table>> = OnceLock::new();
    T.get_or_init(|| toml::from_str(BUNDLED).ok()).as_ref()
}

/// What `<dir>/.git` is.
#[derive(Debug, PartialEq, Eq)]
enum DotGit {
    Dir,
    File,
    Absent,
    Unreadable,
}

fn dot_git(dir: &Path) -> DotGit {
    match std::fs::symlink_metadata(dir.join(".git")) {
        Ok(m) if m.is_dir() => DotGit::Dir,
        Ok(_) => DotGit::File,
        // ENOTDIR: `dir` is a file, so it has no `.git`.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(20) => {
            DotGit::Absent
        }
        Err(_) => DotGit::Unreadable,
    }
}

/// A main checkout the policy protects: `.git` is a directory and it is no session scratchpad.
fn protected_main(dir: &Path) -> Option<bool> {
    match dot_git(dir) {
        DotGit::Dir => Some(!crate::mission::in_session_scratchpad(dir)),
        DotGit::File | DotGit::Absent => Some(false),
        DotGit::Unreadable => None,
    }
}

/// The protected roots, computed once per judgement and only when an operand needs them.
struct Roots<'a> {
    cwd: &'a str,
    cell: OnceCell<Vec<PathBuf>>,
}

impl<'a> Roots<'a> {
    fn new(cwd: &'a str) -> Self {
        Roots {
            cwd,
            cell: OnceCell::new(),
        }
    }

    fn get(&self) -> &[PathBuf] {
        self.cell.get_or_init(|| {
            let mut out = Vec::new();
            if let Some(h) = std::env::var("HOME").ok().filter(|h| h.starts_with('/')) {
                out.push(resolve(&h, "/"));
            }
            let project = std::env::var("CLAUDE_PROJECT_DIR").ok();
            for base in [Some(self.cwd), project.as_deref()].into_iter().flatten() {
                if base.is_empty() {
                    continue;
                }
                for r in repo_roots(base) {
                    if protected_main(&r) == Some(true) {
                        out.push(resolve(&r.display().to_string(), "/"));
                    }
                }
            }
            out
        })
    }
}

/// The reason of an added Deny, `None` when no deleted or moved operand of the command is the
/// main checkout, a parent of it or a top-level entry of it.
pub fn deny(cmd: &str, cwd: &str) -> Option<String> {
    let Some(t) = table() else {
        return Some(
            "blastguard rules failed to load: rules/main_delete.toml is unreadable".to_string(),
        );
    };
    let named = t.deleter.iter().map(|d| &d.name).chain(&t.interpreters);
    if !named.into_iter().any(|n| cmd.contains(n.as_str())) {
        return None;
    }
    let roots = Roots::new(cwd);
    if let Some(r) = check_line(cmd, Some(cwd.to_string()), t, &roots, 0) {
        return Some(r);
    }
    // A `cd` inside `( ... )` ends with the group, but `check_line` reads the line flat and keeps
    // it. So on a line with a group, every command is also judged as if no `cd` took effect.
    if !cmd.contains('(') {
        return None;
    }
    crate::project_policy::simple_command_texts(cmd, cwd)
        .iter()
        .find_map(|piece| check_line(piece, Some(cwd.to_string()), t, &roots, 0))
}

/// Does a path token of an interpreter program (`python3 -c`, `node -e`) equal or contain a
/// protected root? Used by the literal scan, which has a verb and a path but no working
/// directory of its own: the hook process's cwd stands in for it.
pub(crate) fn text_names_protected_root(token: &str) -> bool {
    let cwd = std::env::current_dir()
        .map(|c| c.display().to_string())
        .unwrap_or_default();
    let roots = Roots::new(&cwd);
    let p = resolve(token, "/");
    roots.get().iter().any(|r| r.starts_with(&p))
}

fn check_line(
    cmd: &str,
    cwd: Option<String>,
    t: &Table,
    roots: &Roots,
    depth: usize,
) -> Option<String> {
    let env = hook_env(cwd.as_deref().unwrap_or(""));
    // An unreadable line is judged by the other layers; nothing here is determined.
    let cmds = policy_commands(cmd, &env).ok()?;
    let mut dir = cwd;
    for (ci, c) in cmds.iter().enumerate() {
        let vs = views(&c.argv);
        let mut view_dir = dir.clone();
        for (i, v) in vs.iter().enumerate() {
            if i > 0 {
                view_dir = after_wrapper(vs[i - 1], v, view_dir);
            }
            let fed = vs[..i]
                .iter()
                .any(|w| w.first().and_then(known).map(basename) == Some("xargs"));
            let feed = if fed {
                feed_words(&cmds[..ci], t)
            } else {
                Vec::new()
            };
            if let Some(hit) = check_view(v, view_dir.as_deref(), &feed, t, roots) {
                return Some(hit);
            }
            if depth < MAX_SHELL_C_DEPTH {
                if let Some(script) = shell_c_script(v) {
                    if let Some(r) = check_line(&script, view_dir.clone(), t, roots, depth + 1) {
                        return Some(r);
                    }
                }
            }
        }
        dir = after_cd(&c.argv, dir);
    }
    None
}

/// The words of the `echo` / `printf` just before an `xargs` (its operands, when it is piped in).
fn feed_words(before: &[crate::detect::expand::PolicyCmd], t: &Table) -> Vec<String> {
    let Some(prev) = before.last() else {
        return Vec::new();
    };
    let name = prev.argv.first().and_then(known).map(basename);
    if !name.is_some_and(|n| t.feeders.iter().any(|f| f == n)) {
        return Vec::new();
    }
    prev.argv[1..]
        .iter()
        .filter_map(known)
        .filter(|w| !w.starts_with('-'))
        .map(str::to_string)
        .collect()
}

/// One operand that is deleted, or moved away (`dest`: `Some(None)` when the destination is not
/// determined).
struct Target {
    raw: String,
    dest: Option<Option<String>>,
}

fn del(raw: String) -> Target {
    Target { raw, dest: None }
}

fn check_view(
    v: &[WordVal],
    dir: Option<&str>,
    feed: &[String],
    t: &Table,
    roots: &Roots,
) -> Option<String> {
    let name = basename(known(v.first()?)?);
    let args = &v[1..];
    if t.interpreters.iter().any(|i| name.starts_with(i.as_str())) {
        let rest: Vec<&str> = args.iter().filter_map(known).collect();
        let hit = |tok: &str| {
            let p = resolve(tok, "/");
            roots.get().iter().any(|r| r.starts_with(&p))
        };
        if let Some(path) = crate::detect::interpreter_protected_root(name, &rest, &hit) {
            return Some(reason(
                &path,
                "is the main checkout, the home directory or a parent of one (named in an \
                 interpreter program)",
            ));
        }
    }
    let d = t.deleter.iter().find(|d| d.name == name)?;
    let targets = match d.kind.as_str() {
        "rm" => rm_targets(d, args, feed),
        "mv" => mv_targets(d, args),
        "find" => find_targets(t, args),
        // an unknown kind in the table is a bug the unit test catches; not judged here
        _ => Vec::new(),
    };
    targets
        .iter()
        .find_map(|x| judge(x, dir, t, roots))
        .map(|(path, why)| reason(&path, &why))
}

fn is_flag(w: &str) -> bool {
    w.starts_with('-') && w.len() > 1
}

/// `flag` is given: exactly, or (a single short letter) inside a short cluster.
fn has_flag(flags: &[String], tok: &str) -> bool {
    flags.iter().any(|f| {
        f == tok
            || (f.len() == 2
                && !tok.starts_with("--")
                && tok.starts_with('-')
                && tok[1..].contains(&f[1..]))
    })
}

fn rm_targets(d: &Deleter, args: &[WordVal], feed: &[String]) -> Vec<Target> {
    let mut recursive = false;
    let mut opts_done = false;
    let mut out: Vec<Target> = Vec::new();
    for w in args {
        let Some(tok) = known(w) else { continue };
        if !opts_done && tok == "--" {
            opts_done = true;
        } else if !opts_done && is_flag(tok) {
            recursive |= has_flag(&d.recursive_flags, tok);
        } else {
            out.push(del(tok.to_string()));
        }
    }
    out.extend(feed.iter().cloned().map(del));
    if recursive {
        out
    } else {
        Vec::new()
    }
}

fn mv_targets(d: &Deleter, args: &[WordVal]) -> Vec<Target> {
    let mut operands: Vec<Option<String>> = Vec::new();
    let mut target_dir: Option<Option<String>> = None;
    let mut opts_done = false;
    let mut i = 0;
    while i < args.len() {
        let tok = known(&args[i]);
        i += 1;
        let Some(tok) = tok else {
            operands.push(None);
            continue;
        };
        if opts_done || !is_flag(tok) {
            operands.push(Some(tok.to_string()));
        } else if tok == "--" {
            opts_done = true;
        } else if d.target_flags.iter().any(|f| f == tok) {
            target_dir = Some(args.get(i).and_then(known).map(str::to_string));
            i += 1;
        } else if let Some(v) = d
            .target_flags
            .iter()
            .find_map(|f| tok.strip_prefix(&format!("{f}=")))
        {
            target_dir = Some(Some(v.to_string()));
        } else if let Some(v) = d.target_flags.iter().find_map(|f| {
            (f.len() == 2 && !tok.starts_with("--"))
                .then(|| tok.strip_prefix(f.as_str()))
                .flatten()
        }) {
            target_dir = Some(Some(v.to_string()));
        } else if d.value_flags.iter().any(|f| f == tok) {
            i += 1;
        }
    }
    let (sources, dest) = match target_dir {
        Some(dest) => (operands, dest),
        None => {
            if operands.len() < 2 {
                return Vec::new();
            }
            let dest = operands.pop().flatten();
            (operands, dest)
        }
    };
    sources
        .into_iter()
        .flatten()
        .map(|raw| Target {
            raw,
            dest: Some(dest.clone()),
        })
        .collect()
}

fn find_targets(t: &Table, args: &[WordVal]) -> Vec<Target> {
    let mut i = 0;
    while args
        .get(i)
        .and_then(known)
        .is_some_and(|x| matches!(x, "-H" | "-L" | "-P"))
    {
        i += 1;
    }
    let start = i;
    while let Some(w) = args.get(i) {
        match known(w) {
            Some(x) if is_flag(x) || matches!(x, "(" | "!" | ")") => break,
            _ => i += 1,
        }
    }
    let points: Vec<String> = args[start..i]
        .iter()
        .filter_map(known)
        .map(str::to_string)
        .collect();
    let expr = &args[i..];
    let words: Vec<&str> = expr.iter().filter_map(known).collect();
    let acts = words.iter().enumerate().any(|(n, x)| {
        t.find.actions.iter().any(|a| a == x)
            || (t.find.exec_flags.iter().any(|a| a == x)
                && words
                    .get(n + 1)
                    .is_some_and(|c| t.find.exec_deleters.iter().any(|e| e == basename(c))))
    });
    let narrowed = words
        .iter()
        .any(|x| t.find.narrowing.iter().any(|n| n == x));
    if !acts || narrowed {
        return Vec::new();
    }
    if args[start..i].is_empty() {
        return vec![del(".".to_string())];
    }
    points.into_iter().map(del).collect()
}

/// `Some((path, why))` when the operand is protected.
fn judge(x: &Target, dir: Option<&str>, t: &Table, roots: &Roots) -> Option<(String, String)> {
    if !x.raw.starts_with('/') && dir.is_none() {
        // relative to a directory the line does not determine
        return None;
    }
    let p = resolve(&x.raw, dir.unwrap_or("/"));
    let shown = p.display().to_string();
    if let Some(r) = roots.get().iter().find(|r| r.starts_with(&p)) {
        let why = if *r == p {
            "is a protected root (the home directory or a main checkout)".to_string()
        } else {
            format!("contains the protected root {}", r.display())
        };
        return Some((shown, why));
    }
    match protected_main(&p) {
        Some(true) => return Some((shown, "is a main checkout".to_string())),
        Some(false) => {}
        None => return Some((shown, "has a .git that cannot be read".to_string())),
    }
    let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else {
        return None;
    };
    match protected_main(parent) {
        Some(false) => return None,
        Some(true) => {}
        None => return Some((shown, "may be an entry of a main checkout".to_string())),
    }
    if t.build_output.iter().any(|b| b == name) {
        return None;
    }
    let meta = match std::fs::symlink_metadata(&p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some((shown, "cannot be read".to_string())),
    };
    if let Some(dest) = &x.dest {
        // a move: only a directory taken out of the checkout loses it
        let inside = dest
            .as_deref()
            .filter(|d| d.starts_with('/') || dir.is_some())
            .map(|d| resolve(d, dir.unwrap_or("/")))
            .is_some_and(|d| d.starts_with(parent));
        if !meta.is_dir() || inside {
            return None;
        }
    }
    let why = "is a top-level entry of the main checkout".to_string();
    match git_ignored(parent, name) {
        Ignore::Ignored => None,
        Ignore::NotIgnored => Some((shown, why)),
        Ignore::Unanswered => Some((shown, format!("{why} (git ignore state not readable)"))),
    }
}

/// What `git check-ignore` says about an entry; `Unanswered` is judged like `NotIgnored`.
enum Ignore {
    Ignored,
    NotIgnored,
    Unanswered,
}

/// Does git ignore the entry `name` of the checkout `dir`?
fn git_ignored(dir: &Path, name: &str) -> Ignore {
    let mut cmd = std::process::Command::new("git");
    harness_core::git_env::scrub(&mut cmd)
        .current_dir(dir)
        .args(["check-ignore", "-q", "--", name]);
    match harness_core::boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT) {
        Determination::Known(out) => match out.code() {
            0 => Ignore::Ignored,
            1 => Ignore::NotIgnored,
            _ => Ignore::Unanswered,
        },
        Determination::Undetermined(_) => Ignore::Unanswered,
    }
}

fn reason(path: &str, why: &str) -> String {
    format!(
        "blastguard: this command deletes or moves away {path}, which {why}. Deleting the main \
         checkout, a directory that contains it, or one of its top-level entries cannot be \
         restored from history (docs/specs/blastguard-policy.md section 0). Build output (`target`, \
         git-ignored entries) and linked worktrees are Allow; if the user wants this, show them \
         the `!` line."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_loads_with_known_kinds() {
        let t = table().expect("rules/main_delete.toml parses");
        for d in &t.deleter {
            assert!(
                matches!(d.kind.as_str(), "rm" | "mv" | "find"),
                "unknown kind {}",
                d.kind
            );
        }
    }

    #[test]
    fn recursive_flag_in_clusters() {
        let flags = vec![
            "-r".to_string(),
            "-R".to_string(),
            "--recursive".to_string(),
        ];
        assert!(has_flag(&flags, "-rf"));
        assert!(has_flag(&flags, "-fR"));
        assert!(has_flag(&flags, "--recursive"));
        assert!(!has_flag(&flags, "-f"));
        assert!(!has_flag(&flags, "--force"));
    }
}
