//! Deleting or moving away the main checkout (docs/specs/blastguard-policy.md section 0: protect
//! the system and the main checkout; everything else is Allow). Called from
//! [`crate::mission::apply`] on a command the filter resolved to Allow.
//!
//! One generic mechanism, driven by the data table `rules/main_delete.toml`: for each simple
//! command (seen through `timeout` / `env` / `sudo` / `xargs` ... wrappers, `&&` `;` `|`,
//! subshells and `sh -c`; the directory is tracked through `cd` / `env -C`), the table says which
//! operands the program deletes or moves away (`rm -r`, `find ... -delete`, `find ... -exec rm`,
//! `mv` sources, `rsync --delete` destinations, `xargs rm` fed by `echo` / `printf`). The
//! programs of interpreters (`python3 -c`, `node -e`, a heredoc body) are read for the calls the
//! table lists (`shutil.rmtree`, `rmSync`, `FileUtils.rm_rf`, `os.system('rm -r ...')` ...), and
//! the path they are given is judged the same way. The string literal an `exec(...)` /
//! `eval(...)` / `compile(...)` runs is program text too and is scanned as a program of its own
//! (`run_literal`; a first argument that is not purely literal is not decoded). Each operand that is determined is resolved
//! (`..` collapsed, symlinks followed, `~` / `~user` / a home-joined path expanded) and is Deny
//! when it
//!   * equals or contains a protected root: the home directory, or a main checkout found from the
//!     payload cwd or `CLAUDE_PROJECT_DIR` (a linked worktree is followed to its main checkout;
//!     a session scratchpad repository is not one);
//!   * is an existing top-level entry of such a main checkout other than build output (`target`,
//!     or anything git ignores). A `mv` of such an entry is Deny only for a directory moved out
//!     of the checkout; renaming a file inside it is Allow.
//!
//! Any other repository is not protected. Undeterminable operands (an unbound variable, a glob,
//! a path built at run time) are Allow, the policy's lean. What is read and cannot be read is
//! Deny: a `.git` that cannot be statted, or `git check-ignore` that does not run to an answer,
//! on an operand that is a candidate. A program longer than `program_limit` is not read.

use crate::deletion::is_system_path;
use crate::detect::expand::{policy_commands, PolicyCmd, WordVal};
use crate::project_policy::{
    basename, find_exec_clauses, hook_env, known, repo_roots, shell_c_script, views,
    MAX_SHELL_C_DEPTH,
};
use crate::protected_write::{after_cd, after_wrapper, resolve};
use harness_core::verdict::Determination;
use serde::Deserialize;
use std::cell::OnceCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const BUNDLED: &str = include_str!("../rules/main_delete.toml");
const GIT_TIMEOUT: Duration = Duration::from_secs(2);
/// How far past a call name its arguments are read.
const ARG_SPAN: usize = 2000;

#[derive(Debug, Deserialize)]
struct Find {
    actions: Vec<String>,
    exec_flags: Vec<String>,
    exec_deleters: Vec<String>,
    narrowing: Vec<String>,
    negations: Vec<String>,
    alternations: Vec<String>,
    prunes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Calls {
    delete: Vec<String>,
    moves: Vec<String>,
    /// Constructors whose first argument is the path a method call on the result acts on.
    #[serde(default)]
    receiver_ctors: Vec<String>,
    /// Methods that move their receiver away (`Path(P).rename(..)`).
    #[serde(default)]
    receiver_moves: Vec<String>,
    shell: Vec<String>,
    chdir: Vec<String>,
    transparent: Vec<String>,
    home_words: Vec<String>,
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
    #[serde(default)]
    delete_flags: Vec<String>,
    #[serde(default)]
    dry_run_flags: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Table {
    build_output: Vec<String>,
    feeders: Vec<String>,
    interpreters: Vec<String>,
    runners: Vec<Vec<String>>,
    program_limit: usize,
    find: Find,
    calls: Calls,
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
fn protected_main(dir: &Path) -> bool {
    dot_git(dir) == DotGit::Dir && !crate::mission::in_session_scratchpad(dir)
}

/// The protected roots, computed once per judgement and only when an operand needs them.
struct Roots<'a> {
    cwd: &'a str,
    cell: OnceCell<(Option<PathBuf>, Vec<PathBuf>)>,
    /// A `~name` word was spelled out before the parse, so the raw words no longer show the `~`.
    tilde_expanded: bool,
}

impl<'a> Roots<'a> {
    fn new(cwd: &'a str) -> Self {
        Roots {
            cwd,
            cell: OnceCell::new(),
            tilde_expanded: false,
        }
    }

    fn load(&self) -> &(Option<PathBuf>, Vec<PathBuf>) {
        self.cell.get_or_init(|| {
            let home = std::env::var("HOME")
                .ok()
                .filter(|h| h.starts_with('/'))
                .map(|h| resolve(&h, "/"));
            let mut mains = Vec::new();
            let project = std::env::var("CLAUDE_PROJECT_DIR").ok();
            for base in [Some(self.cwd), project.as_deref()].into_iter().flatten() {
                if base.is_empty() {
                    continue;
                }
                for r in repo_roots(base) {
                    if protected_main(&r) {
                        mains.push(resolve(&r.display().to_string(), "/"));
                    }
                }
            }
            (home, mains)
        })
    }

    fn home(&self) -> Option<&Path> {
        self.load().0.as_deref()
    }

    fn mains(&self) -> &[PathBuf] {
        &self.load().1
    }

    /// The root that `p` equals or contains.
    fn inside(&self, p: &Path) -> Option<&Path> {
        let (home, mains) = self.load();
        home.iter()
            .chain(mains.iter())
            .map(PathBuf::as_path)
            .find(|r| r.starts_with(p))
    }
}

/// The reason of an added Deny, `None` when no deleted or moved operand of the command is a
/// protected root, a parent of one or a top-level entry of a main checkout.
pub fn deny(cmd: &str, cwd: &str) -> Option<String> {
    let Some(t) = table() else {
        return Some(
            "blastguard rules failed to load: rules/main_delete.toml is unreadable".to_string(),
        );
    };
    let named = t.deleter.iter().map(|d| &d.name).chain(&t.interpreters);
    // Quotes and backslashes inside a word do not change it (`r\m`, `r""m`), so the cheap
    // prefilter reads the text without them.
    let bare: String = cmd
        .chars()
        .filter(|c| !matches!(c, '\\' | '\'' | '"'))
        .collect();
    if !named.into_iter().any(|n| bare.contains(n.as_str())) {
        return None;
    }
    let expanded = expand_tilde_users(cmd);
    let mut roots = Roots::new(cwd);
    roots.tilde_expanded = expanded != cmd;
    let cmd = expanded.as_str();
    if let Some(r) = check_line(cmd, Some(cwd.to_string()), t, &roots, 0) {
        return Some(r);
    }
    if let Some(r) = check_heredocs(cmd, cwd, t, &roots) {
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

/// `~name` words with the home directory of `name` (a sibling of `$HOME`, `/Users/name`) spelled
/// out: the shell parse leaves `~user` undetermined.
fn expand_tilde_users(cmd: &str) -> String {
    if !cmd.contains('~') {
        return cmd.to_string();
    }
    let Some(parent) = std::env::var("HOME")
        .ok()
        .and_then(|h| Path::new(&h).parent().map(Path::to_path_buf))
    else {
        return cmd.to_string();
    };
    let b = cmd.as_bytes();
    let mut out = String::with_capacity(cmd.len());
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        let starts = b[i] == b'~'
            && (i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'('));
        if starts {
            let mut j = i + 1;
            while j < b.len()
                && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'_' | b'.' | b'-'))
            {
                j += 1;
            }
            let ends = j == b.len()
                || matches!(
                    b[j],
                    b'/' | b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b')'
                );
            if j > i + 1 && ends && b[i + 1].is_ascii_alphabetic() {
                let home = parent.join(&cmd[i + 1..j]);
                if home.is_dir() {
                    out.push_str(&cmd[last..i]);
                    out.push_str(&home.display().to_string());
                    last = j;
                }
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out.push_str(&cmd[last..]);
    out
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
        let clauses = exec_clauses(&vs, c, roots);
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
            let clause = enclosing_clause(&clauses, c, v);
            let spelled = clause.and_then(|_| spell_climbing_words(c, v));
            let judged = spelled.as_deref().unwrap_or(v);
            if let Some(hit) =
                check_view(judged, view_dir.as_deref(), &feed, t, roots, depth, clause)
            {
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
fn feed_words(before: &[PolicyCmd], t: &Table) -> Vec<String> {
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
    depth: usize,
    clause: Option<Clause>,
) -> Option<String> {
    let name = basename(known(v.first()?)?);
    if let Some(inner) = strip_runner(t, v) {
        return check_view(inner, dir, feed, t, roots, depth, clause);
    }
    let args = &v[1..];
    if t.interpreters.iter().any(|i| name.starts_with(i.as_str())) {
        let rest: Vec<&str> = args.iter().filter_map(known).collect();
        for (_, program) in crate::detect::interpreter_programs(name, &rest) {
            if let Some(r) = scan_program(program, dir, t, roots, depth) {
                return Some(r);
            }
        }
    }
    let d = t.deleter.iter().find(|d| d.name == name)?;
    let targets = match d.kind.as_str() {
        "rm" | "delete" => rm_targets(d, args, feed),
        "mv" => mv_targets(d, args),
        "find" => find_targets(t, args),
        "rsync" => rsync_targets(d, args),
        // an unknown kind in the table is a bug the unit test catches; not judged here
        _ => Vec::new(),
    };
    let mut targets = targets;
    if let Some(clause) = clause {
        // `{}/..` names a directory above the match: where it lands is not determined.
        if let Some(x) = targets
            .iter()
            .find(|x| x.raw.contains("{}") && x.raw.split('/').any(|p| p == ".."))
        {
            return Some(reason(
                &x.raw,
                "climbs out of the path `find` matched, so where it lands is not determined",
            ));
        }
        // A `find` inside a clause keeps its `{}` start point: its own flags decide.
        if clause == Clause::UnderStartPoints && d.kind != "find" {
            targets.retain(|x| x.raw != "{}");
        }
    }
    judge_all(&targets, dir, t, roots)
}

// ---------------------------------------------------------------- find -exec clauses

/// Where a `{}` of a `find -exec` / `-execdir` / `-ok` / `-okdir` clause can point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clause {
    /// Every enclosing `find` only reaches paths under start points clear of the protected roots.
    UnderStartPoints,
    /// Not shown: `{}` is judged like any other relative word.
    Unconfined,
}

/// The `argv` index range of each exec clause of the `find`s in `vs`, with whether that `find`'s
/// start points confine its `{}`.
fn exec_clauses(vs: &[&[WordVal]], c: &PolicyCmd, roots: &Roots) -> Vec<(Range<usize>, bool)> {
    let mut out = Vec::new();
    for v in vs {
        if v.first().and_then(known).map(basename) != Some("find") {
            continue;
        }
        let found = find_exec_clauses(v);
        if found.is_empty() {
            continue;
        }
        let confined = start_points_confine(v, &found, c, roots);
        for clause in found {
            if let Some(at) = argv_index(c, clause) {
                out.push((at..at + clause.len(), confined));
            }
        }
    }
    out
}

/// The position in `c.argv` where the sub-slice `v` starts.
fn argv_index(c: &PolicyCmd, v: &[WordVal]) -> Option<usize> {
    let first = v.first()?;
    c.argv.iter().position(|w| std::ptr::eq(w, first))
}

fn enclosing_clause(
    clauses: &[(Range<usize>, bool)],
    c: &PolicyCmd,
    v: &[WordVal],
) -> Option<Clause> {
    let at = argv_index(c, v)?;
    let mut enclosing = clauses.iter().filter(|(r, _)| r.contains(&at)).peekable();
    enclosing.peek()?;
    Some(if enclosing.all(|(_, confined)| *confined) {
        Clause::UnderStartPoints
    } else {
        Clause::Unconfined
    })
}

/// `v` with each `{}` word that has a `..` element given its unquoted source text: the parser reads
/// `{}/../x` as a brace pattern with no value, which the deleters would skip. `None` when `v` has
/// no such word.
fn spell_climbing_words(c: &PolicyCmd, v: &[WordVal]) -> Option<Vec<WordVal>> {
    let at = argv_index(c, v)?;
    let mut out = v.to_vec();
    let mut changed = false;
    for (word, raw) in out.iter_mut().zip(c.argv_raw.iter().skip(at)) {
        let text = raw.replace(['\'', '"', '\\'], "");
        if known(word).is_none() && text.contains("{}") && text.split('/').any(|p| p == "..") {
            *word = WordVal::Known(text);
            changed = true;
        }
    }
    changed.then_some(out)
}

/// Every start point of the `find` view `v` is a literal absolute path whose real location is
/// neither a system path, nor in the home or a main checkout, nor a parent of one, and the `find`
/// follows no symlink. Anything not shown is `false`.
fn start_points_confine(
    v: &[WordVal],
    clauses: &[&[WordVal]],
    c: &PolicyCmd,
    roots: &Roots,
) -> bool {
    if roots.tilde_expanded || roots.home().is_none() {
        return false;
    }
    let in_clause = |w: &WordVal| {
        clauses
            .iter()
            .any(|cl| cl.iter().any(|x| std::ptr::eq(x, w)))
    };
    let follows_or_unknown = v[1..]
        .iter()
        .filter(|w| !in_clause(w))
        .any(|w| known(w).is_none_or(|x| x == "-L" || x == "-follow"));
    if follows_or_unknown {
        return false;
    }
    let mut points = v[1..]
        .iter()
        .skip_while(|w| matches!(known(w), Some("-H" | "-P")))
        .take_while(
            |w| !matches!(known(w), Some(x) if is_flag(x) || matches!(x, "(" | "!" | ")" | ",")),
        )
        .peekable();
    points.peek().is_some()
        && points.all(|w| {
            let Some(raw) = argv_index(c, std::slice::from_ref(w)).and_then(|i| c.argv_raw.get(i))
            else {
                return false;
            };
            known(w).is_some_and(|p| clear_start_point(p, raw, roots))
        })
}

fn clear_start_point(point: &str, raw: &str, roots: &Roots) -> bool {
    let expands = |s: &str| s.contains(['*', '?', '[', '{', '}', '~']);
    if !point.starts_with('/')
        || point.split('/').any(|p| p == "..")
        || expands(point)
        || expands(raw)
        || raw.contains(['$', '`'])
    {
        return false;
    }
    let Ok(real) = std::fs::canonicalize(point) else {
        return false;
    };
    let under_root = roots
        .home()
        .into_iter()
        .chain(roots.mains().iter().map(PathBuf::as_path))
        .any(|r| real.starts_with(r));
    !under_root
        && roots.inside(&real).is_none()
        && real.to_str().is_some_and(|r| !is_system_path(r))
}

fn judge_all(targets: &[Target], dir: Option<&str>, t: &Table, roots: &Roots) -> Option<String> {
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
    // A `delete` deleter (`trash`) takes its operands away whether or not a flag says recursive.
    let mut recursive = d.kind == "delete";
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

/// `rsync ... --delete* SRC... DEST`: DEST (a local path) is what loses its files.
fn rsync_targets(d: &Deleter, args: &[WordVal]) -> Vec<Target> {
    let mut deleting = false;
    let mut dry_run = false;
    let mut operands: Vec<Option<String>> = Vec::new();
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
        } else {
            dry_run |= has_flag(&d.dry_run_flags, tok);
            deleting |= d.delete_flags.iter().any(|f| tok.starts_with(f.as_str()));
            if d.value_flags.iter().any(|f| f == tok) {
                i += 1;
            }
        }
    }
    if !deleting || dry_run || operands.len() < 2 {
        return Vec::new();
    }
    match operands.pop().flatten() {
        // `host:path` is a remote destination
        Some(dest) if !dest.split('/').next().is_some_and(|h| h.contains(':')) => {
            vec![del(dest)]
        }
        _ => Vec::new(),
    }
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
    let words: Vec<&str> = args[i..].iter().filter_map(known).collect();
    let f = &t.find;
    let is_action = |n: usize, x: &str| {
        f.actions.iter().any(|a| a == x)
            || (f.exec_flags.iter().any(|a| a == x)
                && words
                    .get(n + 1)
                    .is_some_and(|c| f.exec_deleters.iter().any(|e| e == basename(c))))
    };
    let Some(action) = words.iter().enumerate().position(|(n, x)| is_action(n, x)) else {
        return Vec::new();
    };
    // What is deleted is narrowed when EVERY branch of the expression before the action (split
    // at `-o`) has a positive name / path / regex / empty test whose pattern is not just `*`, or
    // is a `-prune`. A type test, a negated test or a negation next to a group does not narrow.
    let has = |set: &[String], x: &str| set.iter().any(|s| s == x);
    let group = words.iter().any(|x| matches!(*x, "(" | "\\(" | ")"));
    let negated = words.iter().any(|x| has(&f.negations, x));
    let before = &words[..action];
    let mut all = true;
    let mut branch = false;
    for (n, x) in before.iter().enumerate() {
        if has(&f.alternations, x) {
            all &= branch;
            branch = false;
        } else if has(&f.prunes, x) {
            branch = true;
        } else if has(&f.narrowing, x) && !(n > 0 && has(&f.negations, before[n - 1])) {
            let needs_pattern = *x != "-empty";
            branch |= !needs_pattern || before.get(n + 1).is_some_and(|p| *p != "*");
        }
    }
    let narrowed = all && branch && !(group && negated);
    if narrowed {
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
    if let Some(r) = roots.inside(&p) {
        let why = if r == p {
            "is a protected root (the home directory or a main checkout)".to_string()
        } else {
            format!("contains the protected root {}", r.display())
        };
        return Some((shown, why));
    }
    let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else {
        return None;
    };
    if !roots.mains().iter().any(|m| m == parent) {
        return None;
    }
    if t.build_output.iter().any(|b| b == name) {
        return None;
    }
    if name == "{}" {
        // `xargs -I{} CMD <main>/{}`: the entry name is whatever the producer lists, so every
        // top-level entry is a possible operand. A move that stays inside the checkout is fine.
        let inside = x
            .dest
            .as_ref()
            .and_then(|d| d.as_deref())
            .filter(|d| d.starts_with('/') || dir.is_some())
            .map(|d| resolve(d, dir.unwrap_or("/")))
            .is_some_and(|d| d.starts_with(parent));
        return (!inside).then(|| {
            (
                shown,
                "stands for any top-level entry of the main checkout".to_string(),
            )
        });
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
         checkout, the home directory, a directory that contains one of them, or a top-level \
         entry of the main checkout cannot be restored from history \
         (docs/specs/blastguard-policy.md section 0). Build output (`target`, git-ignored \
         entries), linked worktrees and other repositories are Allow; if the user wants this, \
         show them the `!` line."
    )
}

// ---------------------------------------------------------------- interpreter programs

/// One piece of a path expression in an interpreter program.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// A string literal.
    Lit(String),
    /// The home directory (`HOME`, `expanduser`, `homedir`, `Path.home`).
    Home,
    /// Anything the text does not determine (a call result, an unassigned variable).
    Other,
}

/// One argument of a call found in a program, as a list of pieces; `list` when it is `[...]`.
#[derive(Default)]
struct Arg {
    pieces: Vec<Piece>,
    list: bool,
    seen: bool,
}

impl Arg {
    fn lits(&self) -> Vec<&str> {
        self.pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Lit(s) => Some(s.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// Variables the program assigns exactly once, to a determined value.
type Vars = std::collections::HashMap<String, Vec<Piece>>;

/// Does call token `tok` (`shutil.rmtree`, `.rmSync`, `FileUtils.rm_rf`) name one of `entries`?
/// An entry matches at the end of the token, after a `.` or `:` (or the whole token).
fn names_call(tok: &str, entries: &[String]) -> bool {
    entries.iter().any(|e| {
        tok.ends_with(e.as_str())
            && (e.starts_with('.')
                || tok.len() == e.len()
                || matches!(tok.as_bytes()[tok.len() - e.len() - 1], b'.' | b':'))
    })
}

/// The index of the `)` that closes the `(` at `open`, over code bytes only.
fn match_close(b: &[u8], mask: &[bool], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for k in open..b.len() {
        if !mask[k] {
            continue;
        }
        match b[k] {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// The index of the `(` that the `)` at `close` closes.
fn match_open(b: &[u8], mask: &[bool], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for k in (0..=close).rev() {
        if !mask[k] {
            continue;
        }
        match b[k] {
            b')' => depth += 1,
            b'(' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// The path of a table constructor call that STARTS at `from` (`Path('d')`), followed by any
/// `/ 'name'` joins (`Path('d') / 'x'`), and the index just after it.
fn ctor_path(
    b: &[u8],
    mask: &[bool],
    from: usize,
    c: &Calls,
    vars: &Vars,
    roots: &Roots,
) -> Option<(String, usize)> {
    let mut e = from;
    while e < b.len() && mask[e] && is_ident(b[e]) {
        e += 1;
    }
    let ctor = std::str::from_utf8(&b[from..e]).ok()?;
    if !c.receiver_ctors.iter().any(|x| x == ctor) || b.get(e) != Some(&b'(') {
        return None;
    }
    let close = match_close(b, mask, e)?;
    let args = call_args(b, e, c, vars)?;
    let mut path = value(&args.first()?.pieces, roots)?;
    let mut at = close + 1;
    loop {
        let mut k = at;
        while k < b.len() && matches!(b[k], b' ' | b'\t') {
            k += 1;
        }
        if b.get(k) != Some(&b'/') {
            break;
        }
        k += 1;
        while k < b.len() && matches!(b[k], b' ' | b'\t') {
            k += 1;
        }
        let q = *b.get(k)?;
        if !matches!(q, b'\'' | b'"') {
            return None;
        }
        let end = b[k + 1..].iter().position(|x| *x == q)? + k + 1;
        let part = std::str::from_utf8(&b[k + 1..end]).ok()?;
        path = format!(
            "{}/{}",
            path.trim_end_matches('/'),
            part.trim_start_matches('/')
        );
        at = end + 1;
    }
    Some((path, at))
}

/// The path a `.method` token applied to a table constructor (`Path('d').rename(..)`,
/// `(Path('d') / 'x').rename(..)`) or to a variable assigned exactly once from one
/// (`p = Path('d'); p.rename(..)`) stands for. `dot` is the index of the `.`; `name` the variable
/// before it, if the token is `name.method`.
fn receiver_target(
    b: &[u8],
    mask: &[bool],
    dot: usize,
    name: Option<&str>,
    c: &Calls,
    vars: &Vars,
    roots: &Roots,
) -> Option<String> {
    if let Some(name) = name {
        let mut found: Option<String> = None;
        let mut count = 0;
        let mut i = 0;
        while i < b.len() {
            if !(mask[i] && is_ident(b[i])) {
                i += 1;
                continue;
            }
            let st = i;
            while i < b.len() && mask[i] && is_ident(b[i]) {
                i += 1;
            }
            if &b[st..i] != name.as_bytes() || (st > 0 && is_ident(b[st - 1])) {
                continue;
            }
            let mut k = i;
            while k < b.len() && matches!(b[k], b' ' | b'\t') {
                k += 1;
            }
            if b.get(k) == Some(&b'=') && b.get(k + 1) != Some(&b'=') {
                count += 1;
                k += 1;
                while k < b.len() && matches!(b[k], b' ' | b'\t') {
                    k += 1;
                }
                found = ctor_path(b, mask, k, c, vars, roots).map(|(p, _)| p);
            }
        }
        return if count == 1 { found } else { None };
    }
    let mut j = dot;
    while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    if j == 0 || b[j - 1] != b')' {
        return None;
    }
    let close = j - 1;
    let open = match_open(b, mask, close)?;
    // a constructor call directly: `Path('d')`
    let mut s = open;
    while s > 0 && is_ident(b[s - 1]) {
        s -= 1;
    }
    if s < open {
        return ctor_path(b, mask, s, c, vars, roots)
            .filter(|(_, end)| *end == close + 1)
            .map(|(p, _)| p);
    }
    // a parenthesised expression: `(Path('d') / 'x')`
    let mut k = open + 1;
    while k < close && matches!(b[k], b' ' | b'\t') {
        k += 1;
    }
    ctor_path(b, mask, k, c, vars, roots)
        .filter(|(_, end)| b[*end..close].iter().all(|x| matches!(x, b' ' | b'\t')))
        .map(|(p, _)| p)
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':')
}

/// `true` for the bytes of `b` that are code: not inside a string literal or a comment.
fn code_mask(b: &[u8]) -> Vec<bool> {
    let mut m = vec![true; b.len()];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let end = match c {
            b'\'' | b'"' | b'`' => {
                let triple = b.get(i + 1) == Some(&c) && b.get(i + 2) == Some(&c);
                let mut j = i + if triple { 3 } else { 1 };
                while j < b.len() {
                    if b[j] == b'\\' {
                        j += 2;
                    } else if triple && b[j..].starts_with(&[c, c, c]) {
                        j += 3;
                        break;
                    } else if !triple && b[j] == c {
                        j += 1;
                        break;
                    } else {
                        j += 1;
                    }
                }
                Some(j)
            }
            b'#' => Some(
                b[i..]
                    .iter()
                    .position(|x| *x == b'\n')
                    .map_or(b.len(), |p| i + p),
            ),
            b'/' if b.get(i + 1) == Some(&b'/') => Some(
                b[i..]
                    .iter()
                    .position(|x| *x == b'\n')
                    .map_or(b.len(), |p| i + p),
            ),
            b'/' if b.get(i + 1) == Some(&b'*') => Some(
                b[i + 2..]
                    .windows(2)
                    .position(|w| w == b"*/")
                    .map_or(b.len(), |p| i + 2 + p + 2),
            ),
            _ => None,
        };
        match end {
            Some(e) => {
                let e = e.min(b.len());
                m[i..e].fill(false);
                i = e.max(i + 1);
            }
            None => i += 1,
        }
    }
    m
}

/// The pieces an identifier chain stands for; `quote_next`: a quote follows it directly.
fn classify(chain: &str, quote_next: bool, c: &Calls, vars: &Vars, out: &mut Vec<Piece>) {
    if quote_next && chain.len() <= 2 && chain.chars().all(|x| "rRfFbBuU".contains(x)) {
        return; // a string prefix: r'..', f".."
    }
    let last = chain.rsplit(['.', ':']).next().unwrap_or(chain);
    let single = !chain.contains(['.', ':']);
    if c.home_words.iter().any(|h| h == last) && (last != "home" || !single) {
        out.push(Piece::Home);
    } else if c.transparent.iter().any(|h| h == last) {
        // a path function: its arguments are the pieces
    } else if let Some(p) = single.then(|| vars.get(chain)).flatten() {
        out.extend(p.iter().cloned());
    } else {
        out.push(Piece::Other);
    }
}

/// The arguments of the call whose name ends just before `at`, up to [`ARG_SPAN`] bytes.
/// `None` when no argument list follows (`rmtree` as a bare word).
fn call_args(b: &[u8], at: usize, c: &Calls, vars: &Vars) -> Option<Vec<Arg>> {
    let mut i = at;
    while i < b.len() && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    let paren = b.get(i) == Some(&b'(');
    if paren {
        i += 1;
    } else if !matches!(b.get(i), Some(b'\'' | b'"' | b'[')) {
        return None;
    }
    Some(parse_args(b, i, paren, c, vars))
}

fn parse_args(b: &[u8], mut i: usize, paren: bool, c: &Calls, vars: &Vars) -> Vec<Arg> {
    let end = b.len().min(i + ARG_SPAN);
    let mut args: Vec<Arg> = Vec::new();
    let mut cur = Arg::default();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut lit: Vec<u8> = Vec::new();
    let mut ident_from: Option<usize> = None;
    while i < end {
        let ch = b[i];
        if let Some(q) = quote {
            if ch == b'\\' && i + 1 < end {
                lit.push(b[i + 1]);
                i += 2;
                continue;
            }
            if ch == q {
                let s = String::from_utf8_lossy(&lit).into_owned();
                cur.pieces.push(if s == "HOME" || s == "USERPROFILE" {
                    Piece::Home
                } else {
                    Piece::Lit(s)
                });
                quote = None;
            } else {
                lit.push(ch);
            }
            i += 1;
            continue;
        }
        if is_ident(ch) {
            ident_from.get_or_insert(i);
            i += 1;
            continue;
        }
        if let Some(s) = ident_from.take() {
            let q = matches!(ch, b'\'' | b'"' | b'`');
            classify(
                &String::from_utf8_lossy(&b[s..i]),
                q,
                c,
                vars,
                &mut cur.pieces,
            );
            cur.seen = true;
        }
        match ch {
            b'\'' | b'"' | b'`' => {
                quote = Some(ch);
                lit.clear();
                cur.seen = true;
            }
            b'(' | b'{' => {
                depth += 1;
                cur.seen = true;
            }
            b'[' => {
                if !cur.seen {
                    cur.list = true;
                }
                depth += 1;
                cur.seen = true;
            }
            b')' | b']' | b'}' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => args.push(std::mem::take(&mut cur)),
            b'\n' | b';' if !paren && depth == 0 => break,
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => cur.seen = true,
        }
        i += 1;
    }
    if let Some(s) = ident_from.take() {
        classify(
            &String::from_utf8_lossy(&b[s..i.min(b.len())]),
            false,
            c,
            vars,
            &mut cur.pieces,
        );
    }
    args.push(cur);
    args
}

/// The path an argument stands for: its pieces joined, `~` expanded. `None` when it is empty or
/// any piece is not determined (so the whole argument is undetermined).
fn value(pieces: &[Piece], roots: &Roots) -> Option<String> {
    if pieces.is_empty() || pieces.contains(&Piece::Other) {
        return None;
    }
    let home = roots.home().map(|h| h.display().to_string());
    let mut out = String::new();
    for (n, p) in pieces.iter().enumerate() {
        let s = match p {
            Piece::Lit(s) if n == 0 && (s == "~" || s.starts_with("~/")) => {
                format!("{}{}", home.as_deref()?, &s[1..])
            }
            Piece::Lit(s) => s.clone(),
            Piece::Home => home.clone()?,
            Piece::Other => return None,
        };
        if s.is_empty() {
            continue;
        }
        if out.is_empty() {
            out = s;
        } else {
            out = format!(
                "{}/{}",
                out.trim_end_matches('/'),
                s.trim_start_matches('/')
            );
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The decoded value of the string literal that is the first argument of the call whose name ends
/// just before `at` (`exec(` ... `)`), when that argument is only literals (adjacent literals join,
/// `\\` `\'` `\"` `\n` `\t` decode, triple quotes work). `None` for anything else — an
/// f-string, a name, `a + b`, a call: that is not decoded here, and is not guessed at.
fn run_literal(b: &[u8], at: usize) -> Option<String> {
    let skip_ws = |mut i: usize| {
        while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        i
    };
    let mut i = skip_ws(at);
    if b.get(i) != Some(&b'(') {
        return None;
    }
    i = skip_ws(i + 1);
    let mut out: Vec<u8> = Vec::new();
    let mut any = false;
    loop {
        let mut raw = false;
        let mut j = i;
        while j < b.len() && j - i < 2 && matches!(b[j], b'r' | b'R' | b'u' | b'U') {
            raw |= matches!(b[j], b'r' | b'R');
            j += 1;
        }
        let q = *b.get(j)?;
        if !matches!(q, b'\'' | b'"') {
            break;
        }
        let triple = b.get(j + 1) == Some(&q) && b.get(j + 2) == Some(&q);
        let qn = if triple { 3 } else { 1 };
        let mut k = j + qn;
        loop {
            let ch = *b.get(k)?;
            if ch == q && (!triple || (b.get(k + 1) == Some(&q) && b.get(k + 2) == Some(&q))) {
                k += qn;
                break;
            }
            if ch == b'\\' && !raw {
                let n = *b.get(k + 1)?;
                match n {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'\\' | b'\'' | b'"' => out.push(n),
                    b'\n' => {}
                    // an escape not decoded here: the literal is not read
                    _ => return None,
                }
                k += 2;
                continue;
            }
            if ch == b'\n' && !triple {
                return None;
            }
            out.push(ch);
            k += 1;
        }
        any = true;
        i = skip_ws(k);
    }
    if !any || !matches!(b.get(i), Some(b',' | b')')) {
        return None;
    }
    String::from_utf8(out).ok()
}

/// Variables the program assigns exactly once (`ROOT = "x"`, `const p = 'x'`), to a value made of
/// literals and the home directory.
fn assigned_once(b: &[u8], mask: &[bool], c: &Calls) -> Vars {
    let mut seen: std::collections::HashMap<String, (usize, usize)> = Default::default();
    let mut i = 0;
    while i < b.len() {
        if !(mask[i] && is_ident(b[i])) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && mask[i] && is_ident(b[i]) {
            i += 1;
        }
        let chain = &b[start..i];
        let before = b[..start].iter().rev().find(|x| !matches!(x, b' ' | b'\t'));
        if chain.iter().any(|x| matches!(x, b'.' | b':')) || before == Some(&b'.') {
            continue;
        }
        let mut k = i;
        while k < b.len() && matches!(b[k], b' ' | b'\t') {
            k += 1;
        }
        let name = String::from_utf8_lossy(chain).into_owned();
        let next = b.get(k).copied();
        let after = b.get(k + 1).copied();
        let entry = seen.entry(name).or_insert((0, 0));
        if next == Some(b'=') && after != Some(b'=') {
            entry.0 += 1;
            entry.1 = k + 1;
        } else if matches!(
            next,
            Some(b'+' | b'-' | b'*' | b'/' | b'%' | b'|' | b'&' | b'^')
        ) && after == Some(b'=')
        {
            entry.0 += 2;
        }
    }
    let empty = Vars::new();
    seen.into_iter()
        .filter(|(_, (n, _))| *n == 1)
        .filter_map(|(name, (_, at))| {
            let args = parse_args(b, at, false, c, &empty);
            let [one] = args.as_slice() else { return None };
            let ok = !one.pieces.is_empty() && !one.pieces.contains(&Piece::Other);
            ok.then(|| (name, one.pieces.clone()))
        })
        .collect()
}

/// Read a program for the calls the table lists. A program over `program_limit` is not read.
/// Calls inside string literals and comments are not calls; `os.chdir` to a literal path moves
/// the directory relative operands are taken from, to anything else makes them undetermined.
fn scan_program(
    program: &str,
    dir: Option<&str>,
    t: &Table,
    roots: &Roots,
    depth: usize,
) -> Option<String> {
    if program.len() > t.program_limit {
        return None;
    }
    let b = program.as_bytes();
    let mask = code_mask(b);
    let c = &t.calls;
    let vars = assigned_once(b, &mask, c);
    let mut cur: Option<String> = dir.map(str::to_string);
    let mut i = 0;
    while i < b.len() {
        if !(mask[i] && is_ident(b[i])) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && mask[i] && is_ident(b[i]) {
            i += 1;
        }
        let tok = &program[start..i];
        // The string literal an `exec(...)` / `eval(...)` / `compile(...)` runs is
        // program text, not data: the masked scan above never sees a call spelled
        // inside it, so it is scanned as a program of its own (policy section 3).
        if matches!(tok, "exec" | "eval" | "compile") && depth < MAX_SHELL_C_DEPTH {
            if let Some(inner) = run_literal(b, i) {
                if let Some(r) = scan_program(&inner, cur.as_deref(), t, roots, depth + 1) {
                    return Some(r);
                }
            }
        }
        if let Some(m) = c.receiver_moves.iter().find(|m| tok.ends_with(m.as_str())) {
            let dot = start + tok.len() - m.len();
            let name = tok.strip_suffix(m.as_str()).filter(|n| !n.is_empty());
            let raw = receiver_target(b, &mask, dot, name, c, &vars, roots);
            let dest = call_args(b, i, c, &vars)
                .and_then(|a| a.first().and_then(|a| value(&a.pieces, roots)));
            if let Some(raw) = raw {
                let targets = [Target {
                    raw,
                    dest: Some(dest),
                }];
                if let Some(r) = judge_all(&targets, cur.as_deref(), t, roots) {
                    return Some(r);
                }
                continue;
            }
        }
        let chdir = names_call(tok, &c.chdir);
        let deletes = names_call(tok, &c.delete);
        let moves = !deletes && names_call(tok, &c.moves);
        let shell = !deletes && !moves && names_call(tok, &c.shell);
        if !(chdir || deletes || moves || shell) {
            continue;
        }
        let Some(args) = call_args(b, i, c, &vars) else {
            continue;
        };
        let first = args.first().and_then(|a| value(&a.pieces, roots));
        if chdir {
            cur = match first {
                Some(v) if v.starts_with('/') => Some(v),
                Some(v) => cur.map(|d| format!("{d}/{v}")),
                None => None,
            };
        } else if deletes || moves {
            let Some(raw) = first else { continue };
            let dest = args.get(1).and_then(|a| value(&a.pieces, roots));
            let targets = [Target {
                raw,
                dest: moves.then_some(dest),
            }];
            if let Some(r) = judge_all(&targets, cur.as_deref(), t, roots) {
                return Some(r);
            }
        } else if depth < MAX_SHELL_C_DEPTH {
            let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
            let mut texts = Vec::new();
            if let Some(a) = args.first() {
                texts.push(a.lits().join(" "));
            }
            let all: Vec<String> = args
                .iter()
                .flat_map(|a| a.lits().into_iter().map(quote).collect::<Vec<_>>())
                .collect();
            texts.push(all.join(" "));
            for text in texts.iter().filter(|x| !x.is_empty()) {
                if let Some(r) = check_line(text, cur.clone(), t, roots, depth + 1) {
                    return Some(r);
                }
            }
        }
    }
    None
}

/// The shell command strings that interpreter calls in `cmd` run (`os.system('git status')`,
/// `subprocess.run(['git', 'push'])`, `execSync("...")`): the program is read from the text
/// itself (a heredoc body) and from every quoted string in it, at any depth (`python3 -c "..."`).
/// Only a string that is the argument of a call the table names under `[calls] shell` counts.
pub fn shell_call_strings(cmd: &str) -> Vec<String> {
    let Some(t) = table() else {
        return Vec::new();
    };
    let mut programs: Vec<String> = vec![cmd.to_string()];
    let mut at = 0;
    while at < programs.len() && programs.len() < 64 {
        let text = programs[at].clone();
        at += 1;
        let b = text.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if !matches!(b[i], b'\'' | b'"') {
                i += 1;
                continue;
            }
            let q = b[i];
            let mut j = i + 1;
            while j < b.len() && b[j] != q {
                if b[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            if j > i + 1 && j <= b.len() && programs.len() < 64 {
                if let Some(inner) = text.get(i + 1..j.min(b.len())) {
                    programs.push(inner.to_string());
                }
            }
            i = j + 1;
        }
    }
    let c = &t.calls;
    let mut out = Vec::new();
    for program in programs.iter().filter(|p| p.len() <= t.program_limit) {
        let b = program.as_bytes();
        let mask = code_mask(b);
        let vars = assigned_once(b, &mask, c);
        let mut i = 0;
        while i < b.len() {
            if !(mask[i] && is_ident(b[i])) {
                i += 1;
                continue;
            }
            let start = i;
            while i < b.len() && mask[i] && is_ident(b[i]) {
                i += 1;
            }
            let tok = &program[start..i];
            if names_call(tok, &c.delete) || names_call(tok, &c.moves) || !names_call(tok, &c.shell)
            {
                continue;
            }
            let Some(args) = call_args(b, i, c, &vars) else {
                continue;
            };
            let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
            if let Some(a) = args.first() {
                out.push(a.lits().join(" "));
            }
            let all: Vec<String> = args
                .iter()
                .flat_map(|a| a.lits().into_iter().map(quote).collect::<Vec<_>>())
                .collect();
            out.push(all.join(" "));
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// Is `base` an interpreter command word: a table name, optionally followed by a version
/// (`python3`, `python3.11`), not a longer word (`python_notes.md`)?
fn is_interpreter(base: &str, t: &Table) -> bool {
    t.interpreters.iter().any(|i| {
        base.strip_prefix(i.as_str())
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    })
}

/// The command word of the last simple command in `head`, seen through assignments, `env` /
/// `sudo` ... and the runners of the table (`uv run`).
fn command_word<'a>(head: &'a str, t: &Table) -> Option<&'a str> {
    let seg = head.rsplit(['&', ';', '|', '(']).next()?;
    let words: Vec<&str> = seg.split_whitespace().collect();
    let mut i = 0;
    loop {
        let w = *words.get(i)?;
        let name = basename(w);
        let assignment = w.contains('=') && !w.starts_with('-') && !w.starts_with('/');
        if assignment || matches!(name, "env" | "sudo" | "time" | "nohup" | "exec" | "command") {
            i += 1;
        } else if let Some(r) = t.runners.iter().find(|r| {
            r[0] == name
                && r[1..]
                    .iter()
                    .enumerate()
                    .all(|(n, x)| words.get(i + 1 + n) == Some(&x.as_str()))
        }) {
            i += r.len();
            while words.get(i).is_some_and(|x| x.starts_with('-')) {
                i += 1;
            }
        } else {
            return Some(name);
        }
    }
}

/// The heredoc bodies of `cmd` that an interpreter reads, judged with the directory the line is in
/// when the heredoc starts.
fn check_heredocs(cmd: &str, cwd: &str, t: &Table, roots: &Roots) -> Option<String> {
    if !cmd.contains("<<") || cmd.len() > t.program_limit {
        return None;
    }
    let mut offset = 0;
    let lines: Vec<&str> = cmd.split('\n').collect();
    let mut n = 0;
    while n < lines.len() {
        let line = lines[n];
        let line_at = offset;
        offset += line.len() + 1;
        n += 1;
        let Some(at) = line.find("<<") else { continue };
        if line[at..].starts_with("<<<") {
            continue;
        }
        let reads = command_word(&line[..at], t).is_some_and(|w| is_interpreter(w, t));
        let spec = line[at + 2..].trim_start_matches('-').trim_start();
        let delim: String = spec
            .trim_start_matches(['\'', '"', '\\'])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if delim.is_empty() {
            continue;
        }
        let mut body = String::new();
        let mut m = n;
        while m < lines.len() && lines[m].trim() != delim {
            body.push_str(lines[m]);
            body.push('\n');
            m += 1;
        }
        // lines up to the terminator belong to this heredoc
        n = (m + 1).min(lines.len());
        offset = lines[..n].iter().map(|l| l.len() + 1).sum();
        if !reads {
            continue;
        }
        let prefix = &cmd[..line_at + at];
        let dir = dir_before(prefix, cwd);
        if let Some(r) = scan_program(&body, dir.as_deref(), t, roots, 0) {
            return Some(r);
        }
    }
    None
}

/// The directory the commands of `prefix` leave the line in (`None` when it is not determined).
fn dir_before(prefix: &str, cwd: &str) -> Option<String> {
    let env = hook_env(cwd);
    let Ok(cmds) = policy_commands(prefix, &env) else {
        return (!prefix.contains("cd ")).then_some(cwd.to_string());
    };
    let mut dir = Some(cwd.to_string());
    for c in &cmds {
        dir = after_cd(&c.argv, dir);
    }
    dir
}

/// `v` without a leading runner (`uv run`, `npx`) and its flags.
fn strip_runner<'a>(t: &Table, v: &'a [WordVal]) -> Option<&'a [WordVal]> {
    let name = basename(known(v.first()?)?);
    let r = t.runners.iter().find(|r| r[0] == name)?;
    let mut i = 1;
    for w in &r[1..] {
        if known(v.get(i)?)? != w {
            return None;
        }
        i += 1;
    }
    while v.get(i).and_then(known).is_some_and(|x| x.starts_with('-')) {
        i += 1;
    }
    Some(&v[i..]).filter(|x| !x.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls() -> &'static Calls {
        &table().expect("rules/main_delete.toml parses").calls
    }

    #[test]
    fn table_loads_with_known_kinds() {
        let t = table().expect("rules/main_delete.toml parses");
        for d in &t.deleter {
            assert!(
                matches!(d.kind.as_str(), "rm" | "delete" | "mv" | "find" | "rsync"),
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

    #[test]
    fn call_names_match_at_a_boundary() {
        let t = table().unwrap();
        assert!(names_call("shutil.rmtree", &t.calls.delete));
        assert!(names_call(".rmSync", &t.calls.delete));
        assert!(names_call("FileUtils.rm_rf", &t.calls.delete));
        assert!(names_call("fs.rm", &t.calls.delete));
        assert!(!names_call("form", &t.calls.delete));
        assert!(!names_call("os.system", &t.calls.delete));
        assert!(names_call("os.system", &t.calls.shell));
    }

    #[test]
    fn arguments_are_pieces() {
        let b = b"rmtree(os.path.join(HOME, 'a', \"b\"), ignore_errors=True)";
        let args = call_args(b, "rmtree".len(), calls(), &Vars::new()).unwrap();
        assert_eq!(
            args[0].pieces,
            vec![
                Piece::Home,
                Piece::Lit("a".to_string()),
                Piece::Lit("b".to_string())
            ]
        );
        assert_eq!(args.len(), 2);
        assert!(call_args(b"rmtree + 1", 6, calls(), &Vars::new()).is_none());
        // a variable that is merely named `home` is not the home directory
        let args = call_args(b"rmtree(home)", 6, calls(), &Vars::new()).unwrap();
        assert_eq!(args[0].pieces, vec![Piece::Other]);
    }

    #[test]
    fn strings_and_comments_are_not_code() {
        let p = b"a('x rmtree(1)') # rmtree(2)\nrmtree(3)";
        let m = code_mask(p);
        let s: String = p
            .iter()
            .zip(&m)
            .map(|(c, k)| if *k { *c as char } else { ' ' })
            .collect();
        assert_eq!(s.matches("rmtree").count(), 1);
    }
}
