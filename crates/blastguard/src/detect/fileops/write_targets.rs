//! Write targets of commands that are not `>` redirects, fed to the SAME
//! protected-path judgement a `cp` destination / `tee` target / `sort -o`
//! output goes through (`protected_path_block`, so symlinks are followed).
//!
//! Backlog 96faed52 / 4e7fc8e2. Shapes that reached `Allow`:
//!
//! * `git <any subcommand> --output=FILE` (also `--output FILE`; `diff`, `log`,
//!   `show`, `stash show -p`, `reflog`, an alias such as `-c alias.dd=diff dd`),
//!   `git archive -o|--output FILE`, `git format-patch -o|--output-directory
//!   DIR`, `git bundle create FILE`, `git config --file|-f FILE` (a write form),
//!   `git worktree add|move … PATH`, `git checkout-index --prefix=DIR/`, `git
//!   init [DIR]` / `--separate-git-dir` / `--git-dir=DIR init`, `git clone SRC
//!   [DIR]`: git itself writes (or creates a checkout / repository at) the named
//!   path.
//! * `touch NAME` / `mkdir NAME` where `NAME` is a DANGLING symlink whose
//!   target is a protected path (`touch` creates the target through the link),
//!   or where `NAME` lands in a system directory like a `cp` destination.
//!
//! Every git subcommand's words are read by ONE parser (`git/argv.rs`): `--`
//! ends the options, a long option is its unique prefix, a clustered short
//! flag (`-ko DIR`) is taken apart by the option table, a value option takes
//! its value. A word the table cannot place makes the reading undetermined,
//! and then EVERY word that could be a path is judged (as an Ask, never a
//! guess that nothing is written).
//!
//! A relative git target is relative to the process cwd, which only `-C`
//! moves. `--work-tree` does NOT move it: `git --work-tree=W diff
//! --output=REL` writes `REL` under the cwd (observed with real git), so
//! `--work-tree` is dropped from the globals before that base is placed. The
//! one exception is `checkout-index`, which git runs from the work tree top:
//! its `--prefix=REL` is relative to `--work-tree` (observed with real git),
//! and so is the tree it writes when `--work-tree` is given. An env prefix
//! `GIT_DIR=D` / `GIT_WORK_TREE=W` is the env twin of `--git-dir` /
//! `--work-tree` and is judged as a landing too.
//!
//! A DIRECTORY target (`format-patch -o`, `worktree add`, `--prefix`, `init`,
//! `clone`) is judged as a landing: the directory itself being protected, or
//! holding protected paths (`~/.claude`), or being a system directory counts,
//! not only a file named under it ([`dir_block`]). `git init` without an
//! operand creates the repository IN the (`-C`-moved) cwd, so the cwd itself is
//! the landing; `git clone SRC` without a destination clones into the
//! directory named after SRC.
//!
//! Undetermined is never `Allow` (CLAUDE.md §3): a git write value that holds
//! an unexpanded `$`/backtick, or an option that is given without a value, is
//! an Ask, and so is a `-C` directory that cannot be placed while a relative
//! write target is being judged.

mod git_config;
mod unmodelled;

use harness_core::verdict::Determination;

use super::super::git::argv::{parse, Opt, Parsed, Spec};
use super::super::git::{git_global_config_assignments, git_moved_dir};
use super::super::protected_call::operand::decoded;
use super::super::protected_call::{
    physical_landing, protected_ancestor_landing_ask, protected_glob_deny, protected_landing_block,
    protected_path_block, protected_path_lexical_block, system_landing_block, system_path_block,
};
use super::super::words::normalized_command;
use super::super::{has_unresolvable_expansion, Ctx, Decision};
use crate::facts::fileops::class;

/// A write target found in git's arguments: the value as spelled, or `None`
/// when the option was given without one (cannot be determined).
type Found = Option<String>;

/// What git creates at the named path.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// One file is written (`--output=F`, `bundle create F`, `config --file F`).
    File,
    /// A file named on a `git checkout|restore` line (absolute path).
    Named,
    /// A directory is populated or created (`format-patch -o D`, `worktree
    /// add D`, `--prefix=D/`, `init D`, `clone S D`).
    Dir,
    /// The work tree of a verb that writes it: a [`Kind::Dir`] that is also
    /// judged as a directory above `~/.claude`.
    Tree,
    /// A directory named on a `git checkout|restore` line: every git-tracked
    /// file below it is judged as a [`Kind::Named`] file (a protected file
    /// below it is protected); git failing to list them is an Ask.
    Subtree,
}

/// Which directory a relative target is relative to.
#[derive(Clone, Copy, PartialEq)]
enum Base {
    /// The process cwd, moved by `-C`.
    Cwd,
    /// The work tree: `--work-tree` / `GIT_WORK_TREE` when given (checkout-index).
    WorkTree,
}

/// How sure the reading of a target is.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Read from the command line: an unresolved or missing value is an Ask.
    Exact,
    /// Judged only when it is a placeable literal (an env prefix on a
    /// subcommand that may not write there at all): never an Ask for being
    /// unresolved.
    Soft,
    /// A word of a command line that could not be read with certainty: a block
    /// is an Ask, an unresolved word is skipped.
    Guess,
}

struct Target {
    action: String,
    value: Found,
    kind: Kind,
    base: Base,
    mode: Mode,
}

impl Target {
    fn exact(action: &str, value: Found, kind: Kind) -> Target {
        Target {
            action: action.to_string(),
            value,
            kind,
            base: Base::Cwd,
            mode: Mode::Exact,
        }
    }
}

/// The git environment variables of the command's env prefix that move where
/// git writes.
#[derive(Default)]
struct GitEnv {
    git_dir: Option<String>,
    work_tree: Option<String>,
    /// The directory git runs in (moved by `-C`), when it can be placed; set by
    /// the caller, not by the env prefix.
    cwd: Option<std::path::PathBuf>,
}

fn git_env(words: &[&str]) -> GitEnv {
    let mut out = GitEnv::default();
    for w in words {
        let Some((name, value)) = w.split_once('=') else {
            continue;
        };
        let slot = match name {
            "GIT_DIR" => &mut out.git_dir,
            "GIT_WORK_TREE" => &mut out.work_tree,
            _ => continue,
        };
        *slot = Some(decoded(value));
    }
    out
}

// ---- option tables (the shared parser reads the words against these) ----

/// Subcommands without a table: only `--output` is looked for.
const GENERIC: &[Opt] = &[Opt::val("output", None)];
const ARCHIVE: &[Opt] = &[Opt::val("output", Some('o'))];
/// `git push`: only the options whose value is the NEXT word matter, so the
/// remote is read as the first operand.
const PUSH: &[Opt] = &[
    Opt::val("repo", None),
    Opt::val("receive-pack", None),
    Opt::val("exec", None),
    Opt::val("push-option", Some('o')),
    Opt::inline("recurse-submodules"),
    Opt::inline("force-with-lease"),
    Opt::inline("signed"),
];

const INIT: &[Opt] = &[
    Opt::flag("quiet", Some('q')),
    Opt::flag("bare", None),
    Opt::val("template", None),
    Opt::val("separate-git-dir", None),
    Opt::val("object-format", None),
    Opt::val("ref-format", None),
    Opt::val("initial-branch", Some('b')),
    Opt::inline("shared"),
];

const CLONE: &[Opt] = &[
    Opt::flag("local", Some('l')),
    Opt::flag("hardlinks", None),
    Opt::flag("shared", Some('s')),
    Opt::val("reference", None),
    Opt::val("reference-if-able", None),
    Opt::flag("dissociate", None),
    Opt::flag("quiet", Some('q')),
    Opt::flag("verbose", Some('v')),
    Opt::flag("progress", None),
    Opt::flag("checkout", Some('n')),
    Opt::flag("bare", None),
    Opt::flag("mirror", None),
    Opt::val("origin", Some('o')),
    Opt::val("branch", Some('b')),
    Opt::val("upload-pack", Some('u')),
    Opt::val("template", None),
    Opt::val("config", Some('c')),
    Opt::val("depth", None),
    Opt::val("shallow-since", None),
    Opt::val("shallow-exclude", None),
    Opt::flag("single-branch", None),
    Opt::flag("tags", None),
    Opt::inline("recurse-submodules"),
    Opt::inline("recursive"),
    Opt::flag("shallow-submodules", None),
    Opt::flag("remote-submodules", None),
    Opt::val("separate-git-dir", None),
    Opt::val("ref-format", None),
    Opt::val("jobs", Some('j')),
    Opt::flag("sparse", None),
    Opt::val("filter", None),
    Opt::flag("also-filter-submodules", None),
    Opt::val("server-option", None),
    Opt::val("bundle-uri", None),
    Opt::val("revision", None),
    Opt::flag("reject-shallow", None),
    Opt::sflag("ipv4", '4'),
    Opt::sflag("ipv6", '6'),
];

const WORKTREE: &[Opt] = &[
    Opt::flag("force", Some('f')),
    Opt::sval("b", 'b'),
    Opt::sval("B", 'B'),
    Opt::flag("detach", Some('d')),
    Opt::flag("checkout", None),
    Opt::flag("lock", None),
    Opt::val("reason", None),
    Opt::flag("quiet", Some('q')),
    Opt::flag("track", None),
    Opt::flag("guess-remote", None),
    Opt::flag("orphan", None),
    Opt::flag("porcelain", None),
    Opt::val("expire", None),
    Opt::flag("dry-run", Some('n')),
    Opt::flag("verbose", Some('v')),
    Opt::flag("relative-paths", None),
    Opt::sflag("z", 'z'),
];

const BUNDLE: &[Opt] = &[
    Opt::flag("quiet", Some('q')),
    Opt::flag("progress", None),
    Opt::val("version", None),
    Opt::flag("all", None),
    Opt::flag("stdin", None),
];

const CONFIG: &[Opt] = &[
    Opt::flag("global", None),
    Opt::flag("system", None),
    Opt::flag("local", None),
    Opt::flag("worktree", None),
    Opt::val("file", Some('f')),
    Opt::val("blob", None),
    Opt::val("type", None),
    Opt::flag("bool", None),
    Opt::flag("int", None),
    Opt::flag("bool-or-int", None),
    Opt::flag("path", None),
    Opt::flag("expiry-date", None),
    Opt::flag("null", Some('z')),
    Opt::flag("name-only", None),
    Opt::flag("show-origin", None),
    Opt::flag("show-scope", None),
    Opt::flag("includes", None),
    Opt::val("default", None),
    Opt::val("comment", None),
    Opt::flag("replace-all", None),
    Opt::flag("add", None),
    Opt::flag("unset", None),
    Opt::flag("unset-all", None),
    Opt::flag("get", None),
    Opt::flag("get-all", None),
    Opt::flag("get-regexp", None),
    Opt::flag("get-urlmatch", None),
    Opt::flag("get-color", None),
    Opt::flag("get-colorbool", None),
    Opt::flag("list", Some('l')),
    Opt::flag("edit", Some('e')),
    Opt::flag("rename-section", None),
    Opt::flag("remove-section", None),
    Opt::flag("fixed-value", None),
];

/// The `git config` options that only READ.
const CONFIG_READS: &[&str] = &[
    "get",
    "get-all",
    "get-regexp",
    "get-urlmatch",
    "get-color",
    "get-colorbool",
    "list",
];

const CHECKOUT_INDEX: &[Opt] = &[
    Opt::flag("index", Some('u')),
    Opt::flag("quiet", Some('q')),
    Opt::flag("force", Some('f')),
    Opt::flag("all", Some('a')),
    Opt::flag("no-create", Some('n')),
    Opt::val("prefix", None),
    Opt::val("stage", None),
    Opt::flag("temp", None),
    Opt::flag("ignore-skip-worktree-bits", None),
    Opt::sflag("z", 'z'),
    Opt::flag("stdin", None),
];

const FORMAT_PATCH: &[Opt] = &[
    Opt::val("output-directory", Some('o')),
    Opt::val("output", None),
    Opt::flag("stdout", None),
    Opt::flag("keep-subject", Some('k')),
    Opt::flag("numbered", Some('n')),
    Opt::flag("signoff", Some('s')),
    Opt::val("start-number", None),
    Opt::flag("numbered-files", None),
    Opt::val("subject-prefix", None),
    Opt::flag("rfc", None),
    Opt::val("reroll-count", Some('v')),
    Opt::val("filename-max-length", None),
    Opt::flag("cover-letter", None),
    Opt::val("cover-from-description", None),
    Opt::inline("thread"),
    Opt::val("in-reply-to", None),
    Opt::val("to", None),
    Opt::val("cc", None),
    Opt::inline("from"),
    Opt::val("add-header", None),
    Opt::inline("attach"),
    Opt::inline("inline"),
    Opt::val("signature", None),
    Opt::val("signature-file", None),
    Opt::flag("quiet", Some('q')),
    Opt::val("base", None),
    Opt::flag("progress", None),
    Opt::val("interdiff", None),
    Opt::val("range-diff", None),
    Opt::val("creation-factor", None),
    Opt::flag("root", None),
    Opt::flag("no-stat", Some('p')),
    Opt::inline("stat"),
    Opt::flag("numstat", None),
    Opt::flag("shortstat", None),
    Opt::flag("summary", None),
    Opt::flag("minimal", None),
    Opt::flag("patience", None),
    Opt::flag("histogram", None),
    Opt::val("diff-algorithm", None),
    Opt::val("unified", Some('U')),
    Opt::flag("full-index", None),
    Opt::flag("binary", None),
    Opt::flag("ignore-space-change", Some('b')),
    Opt::flag("ignore-all-space", Some('w')),
    Opt::flag("ignore-space-at-eol", None),
    Opt::flag("text", Some('a')),
    Opt::flag("function-context", Some('W')),
    Opt::flag("irreversible-delete", Some('D')),
    Opt::flag("renames", None),
    Opt::inline("find-renames"),
    Opt::inline("find-copies"),
    Opt::flag("find-copies-harder", None),
    Opt::inline("break-rewrites"),
    Opt::sinline("M", 'M'),
    Opt::sinline("C", 'C'),
    Opt::sinline("B", 'B'),
    Opt::flag("ignore-if-in-upstream", None),
    Opt::inline("notes"),
    Opt::flag("merges", None),
    Opt::flag("first-parent", None),
    Opt::flag("all", None),
    Opt::flag("reverse", None),
    Opt::val("max-count", None),
    Opt::val("since", None),
    Opt::val("until", None),
    Opt::val("author", None),
    Opt::val("committer", None),
    Opt::val("grep", None),
    Opt::inline("color"),
    Opt::sflag("N", 'N'),
    Opt::flag("ext-diff", None),
    Opt::flag("prefix", None),
    Opt::val("src-prefix", None),
    Opt::val("dst-prefix", None),
    Opt::val("line-prefix", None),
    Opt::val("inter-hunk-context", None),
    Opt::val("diff-filter", None),
];

/// Every word of `args` that could be a path: operands, the value of an
/// `--opt=V`, the glued value of a short option, and the words after `--`.
fn guess_words(args: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for a in args {
        if let Some(rest) = a.strip_prefix("--") {
            if let Some((_, v)) = rest.split_once('=') {
                out.push(v.to_string());
            }
        } else if a.starts_with('-') {
            if a.len() > 2 {
                out.push(a[2..].to_string());
            }
        } else {
            out.push((*a).to_string());
        }
    }
    out
}

/// `src` named by `git clone`, as the directory git derives from it.
fn clone_derived_name(src: &str, bare: bool) -> Option<String> {
    let s = src.trim_end_matches('/');
    let s = s
        .strip_suffix(".git")
        .or_else(|| s.strip_suffix(".bundle"))
        .unwrap_or(s);
    let s = s.trim_end_matches('/');
    let name = s.rsplit(['/', ':']).next().unwrap_or("");
    if name.is_empty() {
        return None;
    }
    Some(if bare {
        format!("{name}.git")
    } else {
        name.to_string()
    })
}

/// `--git-dir=V` / `--git-dir V` among git's global options.
fn global_git_dir(globals: &[&str]) -> Vec<Found> {
    let parsed = parse(
        globals,
        &Spec {
            tables: &[&[Opt::val("git-dir", None)]],
            lenient: true,
            digits: false,
        },
    );
    parsed
        .hits_of("git-dir")
        .map(|h| h.value.map(str::to_string))
        .collect()
}

/// The values of `--work-tree=V` / `--work-tree V` among git's global options.
fn global_work_tree_values(globals: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < globals.len() {
        let g = globals[i];
        if g == "--work-tree" {
            if let Some(v) = globals.get(i + 1) {
                out.push((*v).to_string());
            }
            i += 2;
        } else {
            if let Some(v) = g.strip_prefix("--work-tree=") {
                out.push(v.to_string());
            }
            i += 1;
        }
    }
    out
}

/// The words after the subcommand, read against `table`; `guess` collects
/// every possible path word when the reading is undetermined.
fn read<'a>(args: &[&'a str], table: &[Opt], digits: bool) -> Parsed<'a> {
    parse(
        args,
        &Spec {
            tables: &[table],
            lenient: false,
            digits,
        },
    )
}

fn add_guesses(out: &mut Vec<Target>, action: &str, p: &Parsed<'_>, args: &[&str], kind: Kind) {
    if p.undetermined.is_empty() {
        return;
    }
    for w in guess_words(args) {
        out.push(Target {
            action: format!("{action} (unreadable command line: {})", p.undetermined[0]),
            value: Some(w),
            kind,
            base: Base::Cwd,
            mode: Mode::Guess,
        });
    }
}

/// The git-tracked files under the directory `dir_abs` (absolute paths) — what
/// `git checkout|restore` rewrites below a named directory (the INDEX side; the
/// tree-ish side is `treeish_files_under`). A git failure is
/// `Undetermined`, never an empty list.
fn tracked_files_under(dir_abs: &str) -> Determination<Vec<String>> {
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C").arg(dir_abs).args(["ls-files", "-z"]);
    let listing = match harness_core::boundary::run_with_timeout(
        &mut cmd,
        std::time::Duration::from_millis(3000),
    ) {
        Determination::Known(o) => o.stdout_on_success(),
        Determination::Undetermined(_) => {
            return Determination::undetermined("git ls-files did not answer");
        }
    };
    match listing {
        Determination::Known(s) => Determination::Known(
            s.split('\0')
                .filter(|f| !f.is_empty())
                // `git ls-files` prints paths relative to the directory it ran in.
                .map(|f| format!("{}/{f}", dir_abs.trim_end_matches('/')))
                .collect(),
        ),
        Determination::Undetermined(_) => {
            Determination::undetermined("git ls-files exited non-zero or gave unreadable output")
        }
    }
}

/// The files the tree-ish `rev` holds below the directory `dir_abs` (absolute
/// paths) — what `git checkout <rev> -- <dir>` / `git restore --source <rev>
/// <dir>` writes even when the index and work tree lack them. `git ls-tree`
/// failing, exiting non-zero or giving unreadable output is `Undetermined`,
/// never an empty list; `rev` is passed as one literal argument (no shell).
fn treeish_files_under(dir_abs: &str, rev: &str) -> Determination<Vec<String>> {
    if rev.is_empty() || rev.starts_with('-') || has_unresolvable_expansion(rev) {
        return Determination::undetermined("the tree-ish is not a readable literal");
    }
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C")
        .arg(dir_abs)
        .args(["ls-tree", "-r", "-z", "--name-only"])
        .arg(rev)
        .args(["--", "."]);
    let listing = match harness_core::boundary::run_with_timeout(
        &mut cmd,
        std::time::Duration::from_millis(3000),
    ) {
        Determination::Known(o) => o.stdout_on_success(),
        Determination::Undetermined(_) => {
            return Determination::undetermined("git ls-tree did not answer");
        }
    };
    match listing {
        Determination::Known(s) => Determination::Known(
            s.split('\0')
                .filter(|f| !f.is_empty())
                // `git ls-tree` prints paths relative to the directory it ran in.
                .map(|f| format!("{}/{f}", dir_abs.trim_end_matches('/')))
                .collect(),
        ),
        Determination::Undetermined(_) => {
            Determination::undetermined("git ls-tree exited non-zero or gave unreadable output")
        }
    }
}

/// Whether git tracks `p` (relative to `cwd`): in the index, or in `rev`.
/// Exit 0 -> tracked, exit 1 (`ls-files --error-unmatch`) -> untracked; with a
/// `rev`, `cat-file -e` exit 0 -> tracked, 1/128 (no such path/rev: git itself
/// would refuse the command) -> not tracked there. Anything else -> undetermined.
fn path_is_tracked(cwd: &std::path::Path, p: &str, rev: Option<&str>) -> Determination<bool> {
    let timeout = std::time::Duration::from_millis(1500);
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C")
        .arg(cwd)
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(p);
    match harness_core::boundary::run_with_timeout(&mut cmd, timeout) {
        Determination::Known(o) if o.code() == 0 => return Determination::Known(true),
        Determination::Known(o) if o.code() == 1 => {}
        _ => return Determination::undetermined("git ls-files did not answer 0 or 1"),
    }
    let Some(rev) = rev else {
        return Determination::Known(false);
    };
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C")
        .arg(cwd)
        .args(["cat-file", "-e"])
        .arg(format!("{rev}:./{p}"));
    match harness_core::boundary::run_with_timeout(&mut cmd, timeout) {
        Determination::Known(o) if o.code() == 0 => Determination::Known(true),
        Determination::Known(o) if o.code() == 1 || o.code() == 128 => Determination::Known(false),
        _ => Determination::undetermined("git cat-file did not answer 0, 1 or 128"),
    }
}

/// The files `git checkout|restore` writes when the command line names ONLY
/// existing regular files or git-tracked paths — `None` for everything else (an
/// unknown option, a pathspec magic/glob word, a directory, an untracked
/// non-file such as a branch name, an unresolved expansion, an unknown cwd).
/// `None` keeps the whole-tree landing judgment: an undeterminable shape is
/// never narrowed, and when git cannot answer `und` is set (the caller turns it
/// into an Ask). A `None` with path operands present and no whole-tree reading
/// possible (an option or tree-ish word that cannot be read) always sets `und`.
/// Independent of the return value, every file operand seen before the loop
/// ends is pushed to `named_files` (the caller judges each as a named path) and
/// every directory operand to `named_dirs` together with the tree-ish (judged
/// as a named path, as a tree that may hold protected paths, and — with a
/// tree-ish — through the files that tree-ish holds below it, see
/// `treeish_files_under`); a directory no longer aborts the scan,
/// so operand order cannot hide a protected file.
/// `checkout` options that take no value (`-q`, `--no-overlay`, `--ours`, …)
/// are skipped; any other dash word is undetermined. `-` is the tree-ish
/// `@{-1}`. Before `--`, `checkout` may carry one tree-ish; `restore` none.
/// Without `--`, the first word is the tree-ish when it resolves as a commit
/// and more words follow (git's own rule); unresolvable is undetermined.
fn explicit_file_operands(
    sub: &str,
    args: &[&str],
    cwd: Option<&std::path::Path>,
    und: &mut Option<String>,
    named_dirs: &mut Vec<(String, Option<String>)>,
    named_files: &mut Vec<String>,
) -> Option<Vec<String>> {
    let cwd = cwd?;
    if sub == "rm" {
        return super::git_rm::rm_named_files(args, cwd, named_files);
    }
    if sub != "checkout" && sub != "restore" {
        return None;
    }
    // `restore --source <tree-ish>` / `--source=<tree-ish>` / `-s <tree-ish>`
    // only picks where the content comes from; it names no path to write.
    // `-W/--worktree` and `-S/--staged` are known: `-S` alone writes only the
    // index (no file lands), `-W` (alone or with `-S`) writes the files. Any
    // other option, with path operands present, is an unreadable shape (Ask).
    let stripped: Vec<&str>;
    let mut source_rev: Option<&str> = None;
    let mut staged = false;
    let mut worktree = false;
    let mut unknown_opt: Option<&str> = None;
    let args: &[&str] = if sub == "restore" {
        let mut v = Vec::new();
        let mut i = 0;
        let mut before_dd = true;
        while i < args.len() {
            let a = args[i];
            if a == "--" {
                before_dd = false;
            }
            if before_dd && (a == "--source" || a == "-s") && i + 1 < args.len() {
                source_rev = Some(args[i + 1]);
                i += 2;
                continue;
            }
            if before_dd && a.starts_with("--source=") {
                source_rev = a.strip_prefix("--source=");
                i += 1;
                continue;
            }
            if before_dd && a.starts_with("-s") && !a.starts_with("--") && a.len() > 2 {
                source_rev = a.get(2..);
                i += 1;
                continue;
            }
            if before_dd && (a == "-W" || a == "--worktree") {
                worktree = true;
                i += 1;
                continue;
            }
            if before_dd && (a == "-S" || a == "--staged") {
                staged = true;
                i += 1;
                continue;
            }
            // A short-option bundle made only of `S` / `W` (`-SW`, `-WS`) is
            // exactly `-S` and/or `-W`: git parses a bundle letter by letter.
            if before_dd
                && a.len() > 2
                && a.starts_with('-')
                && !a.starts_with("--")
                && a[1..].chars().all(|c| c == 'S' || c == 'W')
            {
                staged |= a.contains('S');
                worktree |= a.contains('W');
                i += 1;
                continue;
            }
            if before_dd && a.starts_with('-') && a != "--" && unknown_opt.is_none() {
                unknown_opt = Some(a);
            }
            v.push(a);
            i += 1;
        }
        stripped = v;
        &stripped
    } else {
        args
    };
    if let Some(opt) = unknown_opt {
        if args.iter().any(|a| !a.starts_with('-')) || args.contains(&"--") {
            *und = Some(format!(
                "`git restore` option `{opt}` is not one blastguard reads, so which files \
git writes is undetermined"
            ));
        }
        return None;
    }
    let has_dd = args.contains(&"--");
    let (before_raw, paths_raw): (&[&str], &[&str]) = match args.iter().position(|a| *a == "--") {
        Some(i) => (&args[..i], &args[i + 1..]),
        None => (&[], args),
    };
    // `git checkout` options that take no value and change neither which files
    // land nor where they come from; any other dash word is unreadable.
    const CHECKOUT_PLAIN_FLAGS: &[&str] = &[
        "-q",
        "--quiet",
        "--no-overlay",
        "--overlay",
        "--ours",
        "--theirs",
        "-m",
        "--merge",
        "--progress",
        "--no-progress",
    ];
    // Words before `--` (or the leading words without it): options are skipped
    // when known, anything else dash-led is undetermined (never `None` without
    // `und` while path operands exist). `-` is the previous branch `@{-1}`.
    let mut positional_before: Vec<String> = Vec::new();
    let mut bad_opt: Option<&str> = None;
    let mut paths_start = 0usize;
    if sub == "checkout" {
        let lead: &[&str] = if has_dd { before_raw } else { paths_raw };
        let mut idx = 0usize;
        while idx < lead.len() {
            let a = lead[idx];
            if CHECKOUT_PLAIN_FLAGS.contains(&a) {
                idx += 1;
            } else if a == "-" {
                positional_before.push("@{-1}".to_string());
                idx += 1;
                if !has_dd {
                    break;
                }
            } else if a.starts_with('-') && a.len() > 1 {
                if bad_opt.is_none() {
                    bad_opt = Some(a);
                }
                idx += 1;
            } else if has_dd {
                positional_before.push(a.to_string());
                idx += 1;
            } else {
                break;
            }
        }
        if !has_dd {
            paths_start = idx;
        }
    } else {
        positional_before = before_raw.iter().map(|s| (*s).to_string()).collect();
    }
    let paths: &[&str] = if sub == "checkout" && !has_dd {
        paths_raw.get(paths_start..).unwrap_or(&[])
    } else {
        paths_raw
    };
    if let Some(opt) = bad_opt {
        if !paths.is_empty() || has_dd {
            *und = Some(format!(
                "`git {sub}` option `{opt}` is not one blastguard reads, so which files \
git writes is undetermined"
            ));
        }
        return None;
    }
    if positional_before.len() > usize::from(sub == "checkout")
        || positional_before.iter().any(|b| b.starts_with('-'))
    {
        *und = Some(format!(
            "`git {sub}` words before `--` are not a single tree-ish, so which files git \
writes is undetermined"
        ));
        return None;
    }
    if paths.is_empty() {
        return None;
    }
    let mut paths_buf: &[&str] = paths;
    // Without `--`, git takes the first word as the tree-ish when it resolves
    // as a commit and more words follow; otherwise every word is a path.
    let mut nodd_rev: Option<String> = None;
    if sub == "checkout" && !has_dd && positional_before.is_empty() && paths.len() >= 2 {
        let first = decoded(paths[0]);
        if has_unresolvable_expansion(paths[0]) {
            *und = Some("the first word of `git checkout` is an unresolved expansion".to_string());
            return None;
        }
        let mut cmd = std::process::Command::new("git");
        cmd.arg("-C")
            .arg(cwd)
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{first}^{{commit}}"));
        match harness_core::boundary::run_with_timeout(
            &mut cmd,
            std::time::Duration::from_millis(1500),
        ) {
            Determination::Known(o) if o.code() == 0 => {
                nodd_rev = Some(first);
                paths_buf = &paths[1..];
            }
            Determination::Known(o) if o.code() == 1 => {}
            _ => {
                *und = Some(format!(
                    "`git rev-parse --verify` did not say whether `{first}` is a commit, so \
git may take it as the tree-ish"
                ));
                return None;
            }
        }
    }
    let has_tree_dd = has_dd || nodd_rev.is_some();
    let paths = paths_buf;
    // `git restore --staged` without `--worktree` writes only the index.
    if sub == "restore" && staged && !worktree {
        return Some(Vec::new());
    }
    let rev: Option<&str> = if sub == "restore" {
        source_rev
    } else {
        nodd_rev
            .as_deref()
            .or_else(|| positional_before.first().map(String::as_str))
    };
    // Every verdict below leans on git answering for this cwd: when it cannot
    // say it is a repository, the shape is undetermined (never narrowed, never
    // left to the soft whole-tree judgment).
    {
        let mut cmd = std::process::Command::new("git");
        cmd.arg("-C").arg(cwd).args(["rev-parse", "--git-dir"]);
        match harness_core::boundary::run_with_timeout(
            &mut cmd,
            std::time::Duration::from_millis(1500),
        ) {
            Determination::Known(o) if o.code() == 0 => {}
            _ => {
                *und = Some(format!(
                    "`git rev-parse --git-dir` could not confirm `{}` is a repository",
                    cwd.display()
                ));
                return None;
            }
        }
    }
    let mut saw_dir = false;
    for w in paths {
        if has_unresolvable_expansion(w) {
            return None;
        }
        let p = decoded(w);
        let option_like = args.iter().position(|a| *a == "--").is_none() && p.starts_with('-');
        if option_like {
            *und = Some(format!(
                "`git {sub}` operand `{p}` looks like an option, so which files git writes \
is undetermined"
            ));
            return None;
        }
        if p.is_empty() || p.starts_with(':') || p.contains(['*', '?', '[', '\\']) {
            return None;
        }
        // A directory operand is judged as a named path in its own right (a
        // protected dir stays protected) while the whole-tree judgment stays.
        // A path that is not a file on disk (stat failure, deleted) is asked
        // of git: tracked -> judged as the spelled path like `cp`; git says
        // untracked -> the whole-tree judgment; git cannot answer -> undetermined.
        let abs = cwd.join(&p);
        let is_file = match std::fs::symlink_metadata(&abs) {
            Ok(m) if m.is_dir() => {
                named_dirs.push((abs.to_string_lossy().into_owned(), rev.map(str::to_string)));
                saw_dir = true;
                continue;
            }
            Ok(m) => m.is_file(),
            Err(_) => false,
        };
        if !is_file {
            match path_is_tracked(cwd, &p, rev) {
                Determination::Known(true) => {
                    named_files.push(abs.to_string_lossy().into_owned());
                    continue;
                }
                Determination::Known(false) => return None,
                _ => {
                    *und = Some(format!(
                        "git could not say whether `{p}` is tracked, so what git writes is \
undetermined"
                    ));
                    return None;
                }
            }
        }
        // Without `--` an operand that is also a ref makes git switch branch
        // (or take it as the tree-ish): only exit 1 of `rev-parse --verify
        // --quiet` ("not a ref") lets the operand be narrowed to a file; a
        // ref, any other exit, or a spawn failure keeps the whole-tree verdict.
        if !has_tree_dd && sub == "checkout" {
            let spec = format!("{p}^{{commit}}");
            let mut cmd = std::process::Command::new("git");
            cmd.arg("-C")
                .arg(cwd)
                .args(["rev-parse", "--verify", "--quiet"])
                .arg(&spec);
            match harness_core::boundary::run_with_timeout(
                &mut cmd,
                std::time::Duration::from_millis(1500),
            ) {
                Determination::Known(o) if o.code() == 1 => {}
                _ => {
                    *und = Some(format!(
                        "`{p}` is a file but `git rev-parse --verify` did not say it is not \
a ref, so git may switch to it as a branch or restore it as a file"
                    ));
                    return None;
                }
            }
        }
        named_files.push(abs.to_string_lossy().into_owned());
    }
    if saw_dir {
        // A directory operand writes an unknown set of files below it: the
        // whole-tree judgment stays (the named files were judged above).
        return None;
    }
    Some(named_files.clone())
}

/// The write targets of `git <sub> args…`. One lib for every git shape: the
/// per-subcommand arms name the verbs whose targets are not `--output`, and
/// the fall-through scans `--output` for ANY other subcommand (a subcommand
/// git ships, an alias, one this table has never heard of) — an unknown
/// subcommand's `--output` is treated as a write.
fn git_write_targets(
    globals: &[&str],
    env: &GitEnv,
    explicit_work_tree: bool,
    sub: &str,
    args: &[&str],
    judge_unmodelled: bool,
    cfg: &git_config::GitConfig,
) -> Vec<Target> {
    let mut out = Vec::new();
    // An env prefix repoints git's repository / work tree. `init` creates the
    // repository there; any other subcommand may write into it, so it is
    // judged too, but only as a placeable literal.
    let git_dirs: Vec<Found> = global_git_dir(globals)
        .into_iter()
        .chain(env.git_dir.clone().map(Some))
        .collect();
    if sub == "init" {
        for v in &git_dirs {
            out.push(Target::exact("git --git-dir init", v.clone(), Kind::Dir));
        }
    } else if let Some(d) = &env.git_dir {
        out.push(Target {
            action: "GIT_DIR".to_string(),
            value: Some(d.clone()),
            kind: Kind::Dir,
            base: Base::Cwd,
            mode: Mode::Soft,
        });
    }
    let read_only = unmodelled::is_read_only(sub);
    let tree_kind = if unmodelled::writes_work_tree(sub) {
        Kind::Tree
    } else {
        Kind::Dir
    };
    if let Some(wt) = &env.work_tree {
        out.push(Target {
            action: "GIT_WORK_TREE".to_string(),
            value: Some(wt.clone()),
            kind: tree_kind,
            base: Base::Cwd,
            // A value only known at run time cannot be cleared: Ask, unless
            // the verb only reads.
            mode: if !read_only && has_unresolvable_expansion(wt) {
                Mode::Exact
            } else {
                Mode::Soft
            },
        });
    }
    // No `--work-tree` / `GIT_WORK_TREE`: git's work tree is the cwd (moved by
    // `-C`) — the repository's top, or with only `--git-dir` the cwd itself. A
    // verb that writes the work tree writes there; `~/.claude` being a repo, or
    // a `--git-dir` repository pointed at it, makes that a protected landing.
    if !explicit_work_tree && sub != "init" && unmodelled::writes_work_tree(sub) {
        let git_dir_only = !git_dirs.is_empty();
        let mut und: Option<String> = None;
        let mut named_dirs: Vec<(String, Option<String>)> = Vec::new();
        let mut named_files: Vec<String> = Vec::new();
        let narrowed = explicit_file_operands(
            sub,
            args,
            env.cwd.as_deref(),
            &mut und,
            &mut named_dirs,
            &mut named_files,
        );
        for (d, rev) in named_dirs {
            out.push(Target::exact(
                &format!("git {sub} (named directory)"),
                Some(d.clone()),
                Kind::Named,
            ));
            // The directory is also a tree git rewrites below: judged by the
            // same protected-tree check as a whole-tree landing (`dir_block`),
            // and every tracked file below it is judged as a named file.
            out.push(Target::exact(
                &format!("git {sub} (named directory tree)"),
                Some(d.clone()),
                Kind::Tree,
            ));
            out.push(Target::exact(
                &format!("git {sub} (named directory contents)"),
                Some(d.clone()),
                Kind::Subtree,
            ));
            // With a tree-ish, git also writes every file the tree-ish holds
            // below the directory — including ones absent from the index and
            // the work tree. Each is judged as a named file; a listing that
            // cannot be read is an Ask (a valueless Exact target), never "none".
            if let Some(rev) = rev {
                match treeish_files_under(&d, &rev) {
                    Determination::Known(files) => {
                        for f in files {
                            out.push(Target::exact(
                                &format!("git {sub} (named directory contents at `{rev}`)"),
                                Some(f),
                                Kind::Named,
                            ));
                        }
                    }
                    Determination::Undetermined(why) => out.push(Target::exact(
                        &format!(
                            "git {sub} names the directory `{d}` at `{rev}`, and which files \
`{rev}` holds below it could not be determined ({})",
                            why.reason().as_str()
                        ),
                        None,
                        Kind::Named,
                    )),
                }
            }
        }
        for f in named_files {
            out.push(Target::exact(
                &format!("git {sub} (named file)"),
                Some(f),
                Kind::Named,
            ));
        }
        // `GIT_DIR` / `--git-dir` naming a directory that is not there: git
        // cannot find its repository, so the landing is undetermined.
        if (sub == "checkout" || sub == "restore") && und.is_none() {
            if let Some(cwd) = env.cwd.as_deref() {
                for d in git_dirs.iter().flatten() {
                    if !has_unresolvable_expansion(d) && !cwd.join(decoded(d)).is_dir() {
                        und = Some(format!("git dir `{d}` is not an existing directory"));
                        break;
                    }
                }
            }
        }
        if let Some(why) = &und {
            out.push(Target::exact(
                &format!("git {sub} ({why})"),
                None,
                Kind::Dir,
            ));
        }
        match (git_dir_only, narrowed) {
            // Only named existing files are restored: judge those files, not
            // the whole tree (a named protected file is still protected).
            // (Already pushed above from `named_files`.)
            (false, Some(_)) => {}
            _ => out.push(Target {
                action: "git (work tree = cwd)".to_string(),
                value: Some(".".to_string()),
                kind: if git_dir_only { Kind::Tree } else { Kind::Dir },
                base: Base::Cwd,
                mode: Mode::Soft,
            }),
        }
    }
    // `core.worktree` stored in a config file moves the work tree the same way
    // (`git -C R config core.worktree C`, then a plain `git rm -f` in R).
    if !explicit_work_tree && sub != "init" && unmodelled::writes_work_tree(sub) {
        for w in &cfg.core_worktrees {
            out.push(Target {
                action: "git core.worktree (stored)".to_string(),
                value: Some(w.clone()),
                kind: Kind::Tree,
                base: Base::Cwd,
                mode: Mode::Soft,
            });
        }
    }
    // The global twins of the env prefix (`--work-tree=W`, `-c core.worktree=W`)
    // move the tree every subcommand that is not read-only may write
    // (`mv`, `stash`, `am`, `read-tree -u`, `rm -f`, …): the work tree is judged
    // as a landing, exactly as `GIT_WORK_TREE` is. `checkout-index` has its own
    // arm below.
    if sub != "checkout-index" && !read_only {
        for wt in global_work_tree_values(globals) {
            out.push(Target {
                action: "git --work-tree".to_string(),
                value: Some(".".to_string()),
                kind: tree_kind,
                base: Base::WorkTree,
                mode: Mode::Soft,
            });
            // The value itself is only known at run time (`$(…)`): the work
            // tree cannot be placed, so what git writes is undetermined — Ask.
            let plain = decoded(&wt);
            if has_unresolvable_expansion(&plain) {
                out.push(Target::exact("git --work-tree", Some(wt), Kind::Dir));
            }
        }
        for a in git_global_config_assignments(globals) {
            let a = decoded(a);
            if let Some((key, value)) = a.split_once('=') {
                if key.eq_ignore_ascii_case("core.worktree") {
                    out.push(Target {
                        action: "git -c core.worktree".to_string(),
                        value: Some(value.to_string()),
                        kind: Kind::Dir,
                        base: Base::Cwd,
                        mode: Mode::Soft,
                    });
                }
            }
        }
    }
    match sub {
        "bundle" => {
            // `git bundle create FILE …`: FILE is the first operand after `create`.
            let p = read(args, BUNDLE, false);
            if let Some(i) = p.operands.iter().position(|a| *a == "create") {
                out.push(Target::exact(
                    "git bundle create",
                    p.operands.get(i + 1).map(|f| (*f).to_string()),
                    Kind::File,
                ));
            }
            add_guesses(&mut out, "git bundle", &p, args, Kind::File);
        }
        "worktree" => {
            let p = read(args, WORKTREE, false);
            match p.operands.first().copied() {
                // `add [opts] PATH [COMMIT-ISH]`: the first operand is the new checkout.
                Some("add") => out.push(Target::exact(
                    "git worktree add",
                    p.operands.get(1).map(|s| (*s).to_string()),
                    Kind::Dir,
                )),
                // `move WORKTREE NEW-PATH`: the second operand is the destination.
                Some("move") => out.push(Target::exact(
                    "git worktree move",
                    p.operands.get(2).map(|s| (*s).to_string()),
                    Kind::Dir,
                )),
                _ => {}
            }
            add_guesses(&mut out, "git worktree", &p, args, Kind::Dir);
        }
        "config" => {
            let p = read(args, CONFIG, false);
            let read_only = CONFIG_READS.iter().any(|n| p.has(n))
                || matches!(p.operands.first().copied(), Some("get" | "list"));
            if !read_only {
                for h in p.hits_of("file") {
                    out.push(Target::exact(
                        "git config --file",
                        h.value.map(str::to_string),
                        Kind::File,
                    ));
                }
                add_guesses(&mut out, "git config", &p, args, Kind::File);
            }
        }
        "checkout-index" => {
            let p = read(args, CHECKOUT_INDEX, false);
            let mut prefixed = false;
            for h in p.hits_of("prefix") {
                prefixed = true;
                out.push(Target {
                    action: "git checkout-index --prefix".to_string(),
                    value: h.value.map(str::to_string),
                    kind: Kind::Dir,
                    base: Base::WorkTree,
                    mode: Mode::Exact,
                });
            }
            // Without a prefix the files land in the work tree itself — judged
            // only when `--work-tree` names it (the plain cwd form is the
            // ordinary `git checkout-index -a` of a checkout). Named files
            // (`-- settings.json`, `--stdin`) land there just as `-a` does.
            if !prefixed
                && explicit_work_tree
                && (p.has("all") || p.has("stdin") || !p.operands.is_empty())
            {
                out.push(Target {
                    action: "git checkout-index".to_string(),
                    value: Some(".".to_string()),
                    kind: Kind::Tree,
                    base: Base::WorkTree,
                    mode: Mode::Exact,
                });
            }
            let mut g = Vec::new();
            add_guesses(&mut g, "git checkout-index", &p, args, Kind::Dir);
            for t in &mut g {
                t.base = Base::WorkTree;
            }
            out.extend(g);
        }
        "init" => {
            let p = read(args, INIT, false);
            for h in p.hits_of("separate-git-dir") {
                out.push(Target::exact(
                    "git init --separate-git-dir",
                    h.value.map(str::to_string),
                    Kind::Dir,
                ));
            }
            match p.operands.first() {
                Some(d) => out.push(Target::exact("git init", Some((*d).to_string()), Kind::Dir)),
                // No operand: the repository is created in the cwd, unless the
                // git dir is named elsewhere.
                None if git_dirs.is_empty() => {
                    out.push(Target::exact("git init", Some(".".to_string()), Kind::Dir))
                }
                None => {}
            }
            add_guesses(&mut out, "git init", &p, args, Kind::Dir);
            if !p.undetermined.is_empty() {
                out.push(Target {
                    action: "git init (unreadable command line)".to_string(),
                    value: Some(".".to_string()),
                    kind: Kind::Dir,
                    base: Base::Cwd,
                    mode: Mode::Guess,
                });
            }
        }
        "clone" => {
            let p = read(args, CLONE, false);
            for h in p.hits_of("separate-git-dir") {
                out.push(Target::exact(
                    "git clone --separate-git-dir",
                    h.value.map(str::to_string),
                    Kind::Dir,
                ));
            }
            // `git clone SRC [DIR]`: the second operand is the destination;
            // without it git creates the directory named after SRC.
            match (p.operands.first(), p.operands.get(1)) {
                (_, Some(d)) => out.push(Target::exact(
                    "git clone",
                    Some((*d).to_string()),
                    Kind::Dir,
                )),
                (Some(src), None) => {
                    let src = decoded(src);
                    let bare = p.has("bare") || p.has("mirror");
                    match clone_derived_name(&src, bare) {
                        Some(name) if !has_unresolvable_expansion(&name) => {
                            out.push(Target::exact("git clone", Some(name), Kind::Dir))
                        }
                        // A name that is only known at run time lands in the
                        // cwd: the cwd itself is what can be judged.
                        _ => out.push(Target {
                            action: "git clone".to_string(),
                            value: Some(".".to_string()),
                            kind: Kind::Dir,
                            base: Base::Cwd,
                            mode: Mode::Soft,
                        }),
                    }
                }
                (None, None) => {}
            }
            add_guesses(&mut out, "git clone", &p, args, Kind::Dir);
        }
        "push" => {
            // A push to a LOCAL repository writes its object store, refs and (with
            // `receive.denyCurrentBranch=updateInstead`) its work tree. A remote
            // NAME (`origin`) is not a path; a value spelled as one is judged as a
            // landing, only when it can be placed.
            let p = parse(
                args,
                &Spec {
                    tables: &[PUSH],
                    lenient: true,
                    digits: false,
                },
            );
            let remote = p
                .hits_of("repo")
                .next()
                .and_then(|h| h.value)
                .or_else(|| p.operands.first().copied())
                .map(decoded);
            // A configured remote name stands for its URL(s); a word that is not
            // configured may be a local path relative to the cwd (`r.git`); no
            // remote at all pushes to `origin`.
            let name = remote.as_deref().unwrap_or("origin");
            let configured: Vec<&str> = cfg.urls_of(name).collect();
            let candidates: Vec<String> = if configured.is_empty() {
                remote.into_iter().collect()
            } else {
                configured.iter().map(|u| (*u).to_string()).collect()
            };
            for c in candidates {
                let c = decoded(&c);
                let c = c.strip_prefix("file://").unwrap_or(&c).to_string();
                // A network URL or an scp-like `host:path` is not a local path.
                if c.is_empty() || c.contains("://") || c.contains(':') {
                    continue;
                }
                out.push(Target {
                    action: "git push".to_string(),
                    value: Some(c),
                    kind: Kind::Dir,
                    base: Base::Cwd,
                    mode: Mode::Soft,
                });
            }
        }
        "format-patch" => {
            let p = read(args, FORMAT_PATCH, true);
            for h in p.hits_of("output-directory") {
                out.push(Target::exact(
                    "git format-patch -o",
                    h.value.map(str::to_string),
                    Kind::Dir,
                ));
            }
            for h in p.hits_of("output") {
                out.push(Target::exact(
                    "git format-patch --output",
                    h.value.map(str::to_string),
                    Kind::File,
                ));
            }
            add_guesses(&mut out, "git format-patch", &p, args, Kind::Dir);
        }
        _ => {
            let table = if sub == "archive" { ARCHIVE } else { GENERIC };
            let p = parse(
                args,
                &Spec {
                    tables: &[table],
                    lenient: true,
                    digits: true,
                },
            );
            for h in p.hits_of("output") {
                out.push(Target::exact(
                    &format!("git {sub} --output"),
                    h.value.map(str::to_string),
                    Kind::File,
                ));
            }
            // A verb the table has no row for: every word that could be a
            // path is judged (an Ask on a protected / system landing).
            if judge_unmodelled && !unmodelled::is_ordinary(sub) {
                // Helpers that drop a file in the cwd without naming it
                // (`unpack-file` writes `.merge_file_*`): the cwd is a landing.
                // A verb that only reads or prints (`fast-export`,
                // `submodule status`) is not.
                if unmodelled::writes_cwd(sub) {
                    out.push(Target {
                        action: format!("git {sub} (unmodelled subcommand, cwd)"),
                        value: Some(".".to_string()),
                        kind: Kind::Dir,
                        base: Base::Cwd,
                        mode: Mode::Guess,
                    });
                }
                for w in guess_words(args) {
                    out.push(Target {
                        action: format!("git {sub} (unmodelled subcommand)"),
                        value: Some(w),
                        kind: Kind::Dir,
                        base: Base::Cwd,
                        mode: Mode::Guess,
                    });
                }
            }
        }
    }
    out
}

/// `globals` without `--work-tree` (it does not move the process cwd, which is
/// what git resolves a relative write target against).
fn without_work_tree<'a>(globals: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < globals.len() {
        let g = globals[i];
        if g == "--work-tree" {
            i += 2;
        } else if g.starts_with("--work-tree=") {
            i += 1;
        } else {
            out.push(g);
            i += 1;
        }
    }
    out
}

/// A file `git checkout|restore` overwrites. The most severe verdict wins
/// (Deny > Ask, first of equals):
/// 1. `protected_path_block` on the SPELLED path and
///    `overwrite_path_deny_target` (the Q3/Q4 deny-target table) on the spelled
///    path are BOTH evaluated; a Deny returns at once, an Ask is kept;
/// 2. `std::fs::canonicalize(path)`: if the file EXISTS, the resolved path goes
///    through `overwrite_path_deny_target` ONLY (not `protected_path_block`);
///    if canonicalize fails (file absent or unresolvable), `absent_path_block`
///    decides, which judges the joined real-ancestor path with BOTH
///    `protected_path_block` and `overwrite_path_deny_target`, or asks.
fn named_file_block(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    let spelled = named_file_block_if_protected(ctx, action, path);
    if spelled.as_ref().is_some_and(Decision::is_deny) {
        return spelled;
    }
    let resolved = match std::fs::canonicalize(path) {
        Ok(real) => {
            let real = real.to_string_lossy().into_owned();
            let d = super::super::ast::overwrite_path_deny_target(&real, ctx.scope);
            (!matches!(d, Decision::Allow)).then_some(d)
        }
        Err(e) => absent_path_block(ctx, action, path, &e),
    };
    more_severe(spelled, resolved)
}

/// The more severe of two optional verdicts (Deny > Ask > none); on a tie the
/// first wins. Same ordering as the per-target loop in
/// `git_write_target_verdict_one`.
fn more_severe(a: Option<Decision>, b: Option<Decision>) -> Option<Decision> {
    match (a, b) {
        (Some(x), Some(y)) => Some(if !x.is_deny() && y.is_deny() { y } else { x }),
        (x, None) => x,
        (None, y) => y,
    }
}

/// A named path that is not on disk: the nearest existing ancestor is resolved
/// to its real path, the absent components are appended, and the result is
/// judged as a protected path. An existing-but-unresolvable entry on the way (a
/// dangling symlink) or no resolvable ancestor is an Ask, never an Allow.
fn absent_path_block(
    ctx: &Ctx<'_>,
    action: &str,
    path: &str,
    err: &std::io::Error,
) -> Option<Decision> {
    let ask = |why: &str| {
        Some(super::decide::decide_git_write(
            class::GIT_WRITE_UNRESOLVED_REAL,
            action,
            path,
            why,
        ))
    };
    if err.kind() != std::io::ErrorKind::NotFound {
        return ask(&err.to_string());
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = std::path::Path::new(path);
    loop {
        // An entry that exists but did not canonicalize is a dangling link.
        if std::fs::symlink_metadata(cur).is_ok() {
            return ask("a symlink on the path does not resolve");
        }
        let (Some(parent), Some(name)) = (cur.parent(), cur.file_name()) else {
            return ask(&err.to_string());
        };
        tail.push(name.to_os_string());
        if parent.as_os_str().is_empty() {
            return ask(&err.to_string());
        }
        if let Ok(real) = std::fs::canonicalize(parent) {
            let mut full = real;
            for c in tail.iter().rev() {
                full.push(c);
            }
            let full = full.to_string_lossy().into_owned();
            return protected_path_block(ctx, action, &full).or_else(|| {
                let d = super::super::ast::overwrite_path_deny_target(&full, ctx.scope);
                (!matches!(d, Decision::Allow)).then_some(d)
            });
        }
        cur = parent;
    }
}

/// [`named_file_block`] for a file that merely lies below a named directory:
/// a file that is not protected is not a finding (the directory is judged on
/// its own elsewhere), so only a protected-path or deny-target hit counts; both
/// are evaluated and the more severe (Deny over Ask) is returned. A
/// tracked file that no longer exists (git restores it) has no real path to
/// resolve; its spelled path is still judged.
fn named_file_block_if_protected(ctx: &Ctx<'_>, action: &str, path: &str) -> Option<Decision> {
    let deny_target = {
        let d = super::super::ast::overwrite_path_deny_target(path, ctx.scope);
        (!matches!(d, Decision::Allow)).then_some(d)
    };
    more_severe(protected_path_block(ctx, action, path), deny_target)
}

/// A directory landing: the directory as a path (`protected_path_block`), the
/// directory ITSELF being / holding protected paths, at the spelling and at
/// the place its symlinks lead (`protected_landing_block`), and a system
/// directory (`system_landing_block`).
///
/// `creates_child` is true when `dir` names a NEW directory git creates (a
/// worktree, a clone, an init target): its parent is then populated too. A
/// word that is merely GUESSED to be a path (a revision `HEAD`, a verb
/// `status`) names nothing git creates, so it is not.
fn dir_block(ctx: &Ctx<'_>, action: &str, dir: &str, creates_child: bool) -> Option<Decision> {
    if let Some(d) = protected_path_block(ctx, action, dir) {
        return Some(d);
    }
    if let Some(d) = protected_landing_block(ctx, action, dir) {
        return Some(d);
    }
    if let Some(Determination::Known(real)) = physical_landing(dir, ctx.raw_base.as_deref()) {
        if let Some(d) = protected_landing_block(ctx, action, &real) {
            return Some(d);
        }
        // A NEW directory created directly inside a directory that holds
        // protected paths (`git worktree add ../w3` from `-C ~/.claude/hooks`
        // creates `~/.claude/w3`) populates that protected container.
        if creates_child {
            if let Some((parent, _)) = real.trim_end_matches('/').rsplit_once('/') {
                if let Some(d) = protected_landing_block(ctx, action, parent) {
                    return Some(d);
                }
            }
        }
    }
    None
}

/// The context git runs in: `Ok(ctx)` moved by the cumulative `-C` (and the
/// work tree when `globals` carry one), `Err(why)` when it cannot be placed.
fn placed<'a>(ctx: &Ctx<'a>, globals: &[&str]) -> Result<Ctx<'a>, String> {
    match git_moved_dir(ctx.scope, globals, ctx.base_for("git")) {
        Determination::Known(Some(dir)) => Ok(ctx.after_cd(&dir)),
        Determination::Known(None) => Ok(ctx.clone()),
        Determination::Undetermined(why) => Err(why.reason().as_str().to_string()),
    }
}

/// The config files the command reads, read statically — only for a verb that
/// can be an alias (not a builtin), a push (its remote's URL), or a verb that
/// writes the work tree (`core.worktree`). Everything else keeps the empty
/// default: no file is opened for `git status`.
fn config_for(
    ctx: &Ctx<'_>,
    cwd_placed: &Result<Ctx<'_>, String>,
    env_words: &[&str],
    env: &GitEnv,
    globals: &[&str],
    sub: &str,
) -> git_config::GitConfig {
    if !(sub == "push" || !unmodelled::is_builtin(sub) || unmodelled::writes_work_tree(sub)) {
        return git_config::GitConfig::default();
    }
    let cwd = match cwd_placed {
        Ok(c) => c.raw_base.clone(),
        Err(_) => ctx.raw_base.clone(),
    };
    let git_dir = global_git_dir(globals)
        .into_iter()
        .flatten()
        .next()
        .or_else(|| env.git_dir.clone())
        .map(|g| decoded(&g));
    git_config::read(cwd.as_deref(), git_dir.as_deref(), env_words)
}

/// Whether git runs `sub` as a builtin (an alias of that name is ignored).
pub(in crate::detect) fn git_verb_is_builtin(sub: &str) -> bool {
    unmodelled::is_builtin(sub)
}

/// What an alias on this command line means for the verdict.
pub(in crate::detect) enum AliasStep {
    /// Not an alias (or nothing to resolve): judge the line as written.
    None,
    /// The line the alias expands to: globals, verb and arguments, in order.
    Expanded(Vec<String>),
    /// The alias runs a shell command (`!…`): git runs it, blastguard bans it.
    Shell(String),
    /// What the subcommand is cannot be established; the reason says why.
    Unsettled(String),
}

/// Resolve the alias `rest[idx]` names (command line `-c`, repository, user,
/// system and included config, see [`git_config`]) so that every git arm judges
/// the verb git runs, not the alias name. `env` are the words before `git`.
pub(in crate::detect) fn expand_alias(
    ctx: &Ctx<'_>,
    env_words: &[&str],
    rest: &[&str],
    idx: usize,
) -> AliasStep {
    let sub = normalized_command(rest[idx]);
    if unmodelled::is_builtin(&sub) {
        return AliasStep::None;
    }
    let globals = &rest[..idx];
    let args = &rest[idx + 1..];
    let env = git_env(env_words);
    let cwd_globals = without_work_tree(globals);
    let cwd_placed = placed(ctx, &cwd_globals);
    let cfg = config_for(ctx, &cwd_placed, env_words, &env, globals, &sub);
    match unmodelled::resolve_alias(globals, &sub, args, &cfg.aliases) {
        Some(unmodelled::Alias::Verb(verb, verb_args)) => {
            let mut words: Vec<String> = globals.iter().map(|g| (*g).to_string()).collect();
            words.push(verb);
            words.extend(verb_args);
            AliasStep::Expanded(words)
        }
        Some(unmodelled::Alias::Shell(value)) => AliasStep::Shell(value),
        Some(unmodelled::Alias::Unsettled) => AliasStep::Unsettled(format!(
            "the alias chain behind `git {sub}` does not settle on a command"
        )),
        None if !cfg.unreadable.is_empty() => AliasStep::Unsettled(format!(
            "`git {sub}` is not a git builtin and may be an alias, but the git config it would \
come from could not be fully read: {}",
            cfg.unreadable.join("; ")
        )),
        None => AliasStep::None,
    }
}

/// The verdict for a git subcommand's write targets, `Allow` when it has none.
/// `env` are the words before the command (`GIT_DIR=D git …`), `globals` the
/// words before the subcommand (`-C DIR` moves where a relative target is
/// placed), `args` the words after it.
///
/// A global option that git takes ONCE (the last wins) but the line spells
/// more than once is judged per occurrence: every value is placed on its own
/// and the most restrictive verdict wins, so an earlier real value is never
/// dropped unjudged ([`SINGLE_VALUE_GLOBALS`]). `-C` is cumulative in git, so
/// all its values are already read in one pass.
pub(in crate::detect) fn git_write_target_verdict(
    ctx: &Ctx<'_>,
    env: &[&str],
    globals: &[&str],
    sub: &str,
    args: &[&str],
) -> Decision {
    let variants = repeated_option_variants(globals);
    if variants.len() <= 1 {
        return git_write_target_verdict_one(ctx, env, globals, sub, args);
    }
    let verdicts: Vec<Decision> = variants
        .iter()
        .map(|v| {
            let refs: Vec<&str> = v.iter().map(String::as_str).collect();
            git_write_target_verdict_one(ctx, env, &refs, sub, args)
        })
        .collect();
    // Most restrictive: system-harm Deny, Deny, Ask, else Allow.
    let at = verdicts
        .iter()
        .position(Decision::is_system_harm)
        .or_else(|| verdicts.iter().position(Decision::is_deny))
        .or_else(|| verdicts.iter().position(Decision::is_ask));
    match at {
        Some(i) => verdicts.into_iter().nth(i).unwrap_or(Decision::Allow),
        None => Decision::Allow,
    }
}

/// Global options git takes once, with the last occurrence winning (data).
const SINGLE_VALUE_GLOBALS: &[&str] = &["--work-tree", "--git-dir"];

/// One variant of `globals` per occurrence of each repeated
/// [`SINGLE_VALUE_GLOBALS`] option, keeping only that occurrence of it; the
/// single variant `globals` when nothing is repeated.
fn repeated_option_variants(globals: &[&str]) -> Vec<Vec<String>> {
    // (option, start, len) of every occurrence.
    let mut spans: Vec<(&str, usize, usize)> = Vec::new();
    let mut i = 0;
    while i < globals.len() {
        let g = globals[i];
        let hit = SINGLE_VALUE_GLOBALS
            .iter()
            .find(|o| g == **o || g.strip_prefix(**o).is_some_and(|r| r.starts_with('=')));
        let len = match hit {
            Some(o) if g == *o => 2,
            _ => 1,
        };
        let len = len.min(globals.len() - i);
        if let Some(o) = hit {
            spans.push((o, i, len));
        } else if matches!(g, "-C" | "-c" | "--namespace") {
            i += 2;
            continue;
        }
        i += len;
    }
    let mut out: Vec<Vec<String>> = Vec::new();
    for opt in SINGLE_VALUE_GLOBALS {
        let occ: Vec<&(&str, usize, usize)> = spans.iter().filter(|s| s.0 == *opt).collect();
        if occ.len() < 2 {
            continue;
        }
        for keep in &occ {
            let mut v: Vec<String> = Vec::new();
            let mut at = 0;
            while at < globals.len() {
                if let Some(s) = occ.iter().find(|s| s.1 == at) {
                    if s.1 != keep.1 {
                        at += s.2;
                        continue;
                    }
                }
                v.push(globals[at].to_string());
                at += 1;
            }
            out.push(v);
        }
    }
    if out.is_empty() {
        out.push(globals.iter().map(|g| (*g).to_string()).collect());
    }
    out
}

fn git_write_target_verdict_one(
    ctx: &Ctx<'_>,
    env: &[&str],
    globals: &[&str],
    sub: &str,
    args: &[&str],
) -> Decision {
    let env_words = env;
    let env = git_env(env);
    let global_work_tree = globals
        .iter()
        .any(|g| *g == "--work-tree" || g.starts_with("--work-tree="));
    let explicit_work_tree = global_work_tree || env.work_tree.is_some();
    // `-c alias.X=VERB …`: the alias hides the verb, so the verb it stands for
    // is judged too. The alias NAME is judged as an unmodelled verb only when
    // what it stands for is not itself a known verb (an alias to `log` is `log`).
    let cwd_globals = without_work_tree(globals);
    let cwd_placed = placed(ctx, &cwd_globals);
    let cfg = config_for(ctx, &cwd_placed, env_words, &env, globals, sub);
    // The directory git runs in (moved by `-C`); unknown when it cannot be placed.
    let cwd_dir: Option<std::path::PathBuf> = match &cwd_placed {
        Ok(c) => c.raw_base.as_deref().map(std::path::PathBuf::from),
        Err(_) => None,
    };
    let env = GitEnv {
        cwd: cwd_dir,
        ..env
    };
    let alias = match unmodelled::resolve_alias(globals, sub, args, &cfg.aliases) {
        Some(unmodelled::Alias::Verb(verb, verb_args)) => Some((verb, verb_args)),
        _ => None,
    };
    let name_is_unknown_verb = alias
        .as_ref()
        .is_none_or(|(verb, _)| !unmodelled::is_ordinary(verb));
    let mut targets = git_write_targets(
        globals,
        &env,
        explicit_work_tree,
        sub,
        args,
        name_is_unknown_verb,
        &cfg,
    );
    if let Some((verb, verb_args)) = alias {
        let verb_args: Vec<&str> = verb_args.iter().map(String::as_str).collect();
        targets.extend(git_write_targets(
            globals,
            &env,
            explicit_work_tree,
            &verb,
            &verb_args,
            true,
            &cfg,
        ));
    }
    if targets.is_empty() {
        return Decision::Allow;
    }
    // The work tree: `--work-tree` wins over `GIT_WORK_TREE`, as in git.
    let mut wt_globals: Vec<String> = globals.iter().map(|g| (*g).to_string()).collect();
    if let (false, Some(wt)) = (global_work_tree, &env.work_tree) {
        wt_globals.push(format!("--work-tree={wt}"));
    }
    let wt_refs: Vec<&str> = wt_globals.iter().map(String::as_str).collect();
    let wt_placed = placed(ctx, &wt_refs);
    let mut worst = Decision::Allow;
    for target in targets {
        let verdict = (|| -> Decision {
            let Target {
                action,
                value,
                kind,
                base,
                mode,
            } = target;
            let Some(raw) = value else {
                if mode != Mode::Exact {
                    return Decision::Allow;
                }
                return super::decide::decide_git_write(class::GIT_WRITE_NO_VALUE, &action, "", "");
            };
            let path = decoded(&raw);
            if path.is_empty() || has_unresolvable_expansion(&path) {
                if mode != Mode::Exact {
                    return Decision::Allow;
                }
                return super::decide::decide_git_write(
                    class::GIT_WRITE_RUNTIME_PATH,
                    &action,
                    &raw,
                    "",
                );
            }
            let moved = if base == Base::WorkTree {
                &wt_placed
            } else {
                &cwd_placed
            };
            let wctx = match moved {
                Ok(c) => c,
                Err(why) => {
                    // Only an absolute target is independent of the moved directory.
                    if !path.starts_with('/') {
                        if mode == Mode::Soft {
                            return Decision::Allow;
                        }
                        return super::decide::decide_git_write(
                            class::GIT_WRITE_UNPLACED_RELATIVE,
                            &action,
                            &path,
                            why,
                        );
                    }
                    ctx
                }
            };
            let protected = match kind {
                Kind::File => protected_path_block(wctx, &action, &path),
                // A named file `git checkout|restore` overwrites: judged exactly as
                // an ordinary write to it — the protected-path rules AND the Q3/Q4
                // deny-target table, on the spelled and on the symlink-resolved path.
                Kind::Named => named_file_block(wctx, &action, &path),
                // Every tracked file below a named directory is a named file; the
                // listing failing is undetermined (Ask), never "nothing below".
                Kind::Subtree => match tracked_files_under(&path) {
                    // Every listed file is judged and the most severe verdict
                    // wins (Deny > Ask, first of equals): an earlier Ask file
                    // must never hide a later Deny file.
                    Determination::Known(files) => files
                        .iter()
                        .map(|f| named_file_block_if_protected(wctx, &action, f))
                        .fold(None, more_severe),
                    Determination::Undetermined(why) => Some(super::decide::decide_git_write(
                        class::GIT_WRITE_SUBTREE_UNDETERMINED,
                        &action,
                        &path,
                        why.reason().as_str(),
                    )),
                },
                Kind::Dir => dir_block(wctx, &action, &path, mode == Mode::Exact),
                // A work tree that a work-tree-writing verb fills: also an ASK when
                // it is a directory ABOVE ~/.claude (the verb can rewrite
                // `.claude/settings.json` through a tracked name).
                Kind::Tree => dir_block(wctx, &action, &path, false)
                    .or_else(|| protected_ancestor_landing_ask(wctx, &action, &path)),
            };
            if let Some(d) = protected
                .or_else(|| protected_glob_deny(&action, &path))
                .or_else(|| system_landing_block(wctx, &action, &path))
            {
                if mode == Mode::Guess {
                    return super::decide::decide_git_write(
                        class::GIT_WRITE_GUESS_PROTECTED,
                        &action,
                        &path,
                        "",
                    );
                }
                return d;
            }
            Decision::Allow
        })();
        // The most severe verdict across targets wins (Deny > Ask > Allow): an
        // earlier Ask must never hide a later Deny.
        if verdict.is_deny() {
            return verdict;
        }
        if verdict.is_ask() && matches!(worst, Decision::Allow) {
            worst = verdict;
        }
    }
    worst
}

/// Creation verbs (`touch`, `mkdir`): every operand is judged through its
/// symlinks like a `cp` destination, so a dangling link onto a protected path
/// is the protected path, and an operand in a system directory is the same
/// Deny a `cp` there is. `touch -h` / `--no-dereference` changes the link
/// itself, never its target, and is judged as spelled.
pub(super) fn analyze_create(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    // Short letters / long options that consume a value (reference file,
    // timestamp, mode, …) — never a created path.
    let (short_value, long_with_value): (&[char], &[&str]) = match normalized_command(cmd).as_str()
    {
        "touch" => (&['d', 'r', 't', 'A'], &["--date", "--reference", "--time"]),
        _ => (&['m'], &["--mode"]),
    };
    let mut no_deref = false;
    let mut operands: Vec<&str> = Vec::new();
    let mut i = 0;
    let mut after_dd = false;
    while i < rest.len() {
        let t = rest[i];
        if after_dd || t == "-" || !t.starts_with('-') {
            if !t.is_empty() {
                operands.push(t);
            }
            i += 1;
        } else if t == "--" {
            after_dd = true;
            i += 1;
        } else if let Some(body) = t.strip_prefix("--") {
            if body == "no-dereference" {
                no_deref = true;
            }
            // `--opt V` consumes the next word; `--opt=V` is self-contained.
            i += if long_with_value.contains(&t) { 2 } else { 1 };
        } else {
            // A short cluster: the first value letter ends it, taking the rest
            // of the word as its value or, if last, the next word.
            let cluster = &t[1..];
            let mut skip = 1;
            for (pos, c) in cluster.char_indices() {
                if c == 'h' {
                    no_deref = true;
                }
                if short_value.contains(&c) {
                    if pos + c.len_utf8() == cluster.len() {
                        skip = 2;
                    }
                    break;
                }
            }
            i += skip;
        }
    }
    let action = format!("{cmd} target");
    for op in operands {
        let op = decoded(op);
        let hit = if no_deref {
            protected_path_lexical_block(ctx, &action, &op)
                .or_else(|| system_path_block(&action, &op, ctx))
        } else {
            protected_path_block(ctx, &action, &op)
                .or_else(|| system_landing_block(ctx, &action, &op))
        };
        if let Some(d) = hit.or_else(|| protected_glob_deny(&action, &op)) {
            return d;
        }
    }
    Decision::Allow
}
