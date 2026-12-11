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
//! the path they are given is judged the same way. Each operand that is determined is resolved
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

use crate::detect::expand::{policy_commands, PolicyCmd, WordVal};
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
}

#[derive(Debug, Deserialize)]
struct Calls {
    delete: Vec<String>,
    moves: Vec<String>,
    shell: Vec<String>,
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
}

#[derive(Debug, Deserialize)]
struct Table {
    build_output: Vec<String>,
    feeders: Vec<String>,
    interpreters: Vec<String>,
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
}

impl<'a> Roots<'a> {
    fn new(cwd: &'a str) -> Self {
        Roots {
            cwd,
            cell: OnceCell::new(),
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
    if !named.into_iter().any(|n| cmd.contains(n.as_str())) {
        return None;
    }
    let cmd = expand_tilde_users(cmd);
    let cmd = cmd.as_str();
    let roots = Roots::new(cwd);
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
            if let Some(hit) = check_view(v, view_dir.as_deref(), &feed, t, roots, depth) {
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
) -> Option<String> {
    let name = basename(known(v.first()?)?);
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
        "rm" => rm_targets(d, args, feed),
        "mv" => mv_targets(d, args),
        "find" => find_targets(t, args),
        "rsync" => rsync_targets(d, args),
        // an unknown kind in the table is a bug the unit test catches; not judged here
        _ => Vec::new(),
    };
    judge_all(&targets, dir, t, roots)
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

/// `rsync ... --delete* SRC... DEST`: DEST (a local path) is what loses its files.
fn rsync_targets(d: &Deleter, args: &[WordVal]) -> Vec<Target> {
    let mut deleting = false;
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
            deleting |= d.delete_flags.iter().any(|f| tok.starts_with(f.as_str()));
            if d.value_flags.iter().any(|f| f == tok) {
                i += 1;
            }
        }
    }
    if !deleting || operands.len() < 2 {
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
    // Only a POSITIVE name / path / empty test before the action narrows what is deleted. A
    // type test, a negated test, an alternation or a negation next to a group does not.
    let has = |set: &[String], x: &str| set.iter().any(|s| s == x);
    let alternation = words.iter().any(|x| has(&f.alternations, x));
    let group = words.iter().any(|x| matches!(*x, "(" | "\\(" | ")"));
    let negated = words.iter().any(|x| has(&f.negations, x));
    let narrowed = !alternation
        && !(group && negated)
        && words[..action]
            .iter()
            .enumerate()
            .any(|(n, x)| has(&f.narrowing, x) && !(n > 0 && has(&f.negations, words[n - 1])));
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

/// One argument of a call found in a program: its string literals, whether it names the home
/// directory (`expanduser`, `HOME`, `homedir` ...) and whether it is a list (`[...]`).
#[derive(Default)]
struct Arg {
    lits: Vec<String>,
    home: bool,
    list: bool,
    seen: bool,
}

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

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':')
}

/// The arguments of the call whose name ends just before `at` in `b`, up to [`ARG_SPAN`] bytes.
/// `None` when no argument list follows (`rmtree` as a bare word).
fn call_args(b: &[u8], at: usize, home_words: &[String]) -> Option<Vec<Arg>> {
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
    let end = b.len().min(i + ARG_SPAN);
    let mut args: Vec<Arg> = Vec::new();
    let mut cur = Arg::default();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut lit: Vec<u8> = Vec::new();
    let mut ident_from: Option<usize> = None;
    while i < end {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' && i + 1 < end {
                lit.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                cur.lits.push(String::from_utf8_lossy(&lit).into_owned());
                quote = None;
            } else {
                lit.push(c);
            }
            i += 1;
            continue;
        }
        if is_ident(c) && c != b'.' && c != b':' {
            ident_from.get_or_insert(i);
        } else if let Some(s) = ident_from.take() {
            let w = &b[s..i];
            if home_words.iter().any(|h| h.as_bytes() == w) {
                cur.home = true;
            }
        }
        match c {
            b'\'' | b'"' | b'`' => {
                quote = Some(c);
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
            b',' if depth == 0 => {
                args.push(std::mem::take(&mut cur));
            }
            b'\n' | b';' if !paren && depth == 0 => break,
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => cur.seen = true,
        }
        i += 1;
    }
    args.push(cur);
    Some(args)
}

/// The paths the first argument can stand for, as raw operands (`~` expanded; relative ones are
/// resolved against the working directory by [`judge`]).
fn candidates(a: &Arg, roots: &Roots) -> Vec<String> {
    let home = roots.home().map(|h| h.display().to_string());
    let expand = |s: &str| -> String {
        match (&home, s) {
            (Some(h), "~") => h.clone(),
            (Some(h), s) if s.starts_with("~/") => format!("{h}{}", &s[1..]),
            _ => s.to_string(),
        }
    };
    let lits: Vec<&str> = a
        .lits
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let mut out: Vec<String> = lits.iter().map(|s| expand(s)).collect();
    if lits.len() > 1 {
        out.push(expand(&lits.join("/")));
    }
    if let (true, Some(h)) = (a.home, &home) {
        let tail = |s: &str| s.trim_start_matches(['~', '/']).to_string();
        if lits.is_empty() {
            out.push(h.clone());
        }
        for s in &lits {
            out.push(format!("{h}/{}", tail(s)));
        }
        if lits.len() > 1 {
            out.push(format!("{h}/{}", tail(&lits.join("/"))));
        }
    }
    out
}

/// Read a program for the calls the table lists. A program over `program_limit` is not read.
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
    let c = &t.calls;
    let mut i = 0;
    while i < b.len() {
        if !is_ident(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && is_ident(b[i]) {
            i += 1;
        }
        let tok = &program[start..i];
        let deletes = names_call(tok, &c.delete);
        let moves = !deletes && names_call(tok, &c.moves);
        let shell = !deletes && !moves && names_call(tok, &c.shell);
        if !(deletes || moves || shell) {
            continue;
        }
        let Some(args) = call_args(b, i, &c.home_words) else {
            continue;
        };
        if deletes || moves {
            let Some(first) = args.first() else { continue };
            let targets: Vec<Target> = candidates(first, roots)
                .into_iter()
                .map(|raw| Target {
                    raw,
                    dest: moves.then_some(None),
                })
                .collect();
            if let Some(r) = judge_all(&targets, dir, t, roots) {
                return Some(r);
            }
        } else if depth < MAX_SHELL_C_DEPTH {
            let quote = |s: &String| format!("'{}'", s.replace('\'', "'\\''"));
            let mut texts = Vec::new();
            if let Some(first) = args.first() {
                texts.push(first.lits.join(" "));
            }
            let all: Vec<String> = args.iter().flat_map(|a| a.lits.iter().map(quote)).collect();
            texts.push(all.join(" "));
            for text in texts.iter().filter(|x| !x.is_empty()) {
                let d = dir.map(str::to_string);
                if let Some(r) = check_line(text, d, t, roots, depth + 1) {
                    return Some(r);
                }
            }
        }
    }
    None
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
        let head = &line[..at];
        let reads = head.split_whitespace().any(|w| {
            let name = basename(w.trim_matches(|c| c == '\'' || c == '"'));
            t.interpreters.iter().any(|i| name.starts_with(i.as_str()))
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_loads_with_known_kinds() {
        let t = table().expect("rules/main_delete.toml parses");
        for d in &t.deleter {
            assert!(
                matches!(d.kind.as_str(), "rm" | "mv" | "find" | "rsync"),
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
    fn arguments_of_a_call() {
        let hw = vec!["HOME".to_string()];
        let b = b"rmtree(os.path.join(HOME, 'a', \"b\"), ignore_errors=True)";
        let args = call_args(b, "rmtree".len(), &hw).unwrap();
        assert_eq!(args[0].lits, vec!["a".to_string(), "b".to_string()]);
        assert!(args[0].home);
        assert_eq!(args.len(), 2);
        assert!(call_args(b"rmtree + 1", 6, &hw).is_none());
    }
}
