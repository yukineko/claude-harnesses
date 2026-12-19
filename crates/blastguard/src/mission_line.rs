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
    /// Shell-like text may run: the whole-line judgement reads quotes as spaces ([`unquoted`]).
    shellish: bool,
    /// The listing cannot be trusted at all (see [`untrusted`]).
    untrusted: bool,
    /// Per `rm` command of the line with an unquoted pattern operand: its words as typed (the
    /// listing holds `$?` there) and the directories it may run in.
    rm_pattern: Vec<(String, Vec<Option<String>>)>,
}

pub struct LineCtx {
    whole: String,
    /// `whole` as the COMMAND-WORD rules read it: the literals of a written Python file body that
    /// provably never reach a shell blanked (bug 071cc2c6), else `whole` itself.
    words: String,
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

/// An unquoted word that bash reads as plain text but zsh reads as a pattern: `^x`, `x~y`, `#`.
fn zsh_pattern_spelling(raw: &str) -> bool {
    !raw.contains(['\'', '"', '\\'])
        && (raw.starts_with('^')
            || raw.contains(['#', '(', '|'])
            || raw.get(1..).is_some_and(|r| r.contains('~')))
}

/// The last component of a command word with its quotes trimmed.
fn base_word(w: &str) -> &str {
    let w = w.trim_matches(['\'', '"']);
    w.rsplit('/').next().unwrap_or(w)
}

fn is_git_or_rm(w: &str) -> bool {
    matches!(base_word(w), "git" | "rm")
}

/// Command words (any word of a command, by base name) that read a string, stdin or a file as
/// SHELL or program text: shells, `eval` / `source`, `xargs` / `parallel` / `ssh` / `watch` /
/// `trap` / `tmux`-style relays, privilege wrappers that take a script, and the interpreters
/// (whose program text the rules of `mission.rs` read on their own). A command line that holds one
/// of these may run its quoted text, so the raw whole line is also judged.
const TEXT_RUNNERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "fish",
    "ash",
    "rbash",
    "busybox",
    "nu",
    "pwsh",
    "hyperfine",
    "watchexec",
    "entr",
    "npx",
    "nix-shell",
    "just",
    "flock",
    "eval",
    "source",
    "exec",
    "xargs",
    "parallel",
    "ssh",
    "su",
    "sudo",
    "doas",
    "runuser",
    "watch",
    "trap",
    "at",
    "batch",
    "script",
    "expect",
    "osascript",
    "tmux",
    "screen",
    "perl",
    "ruby",
    "node",
    "nodejs",
    "deno",
    "bun",
    "php",
    "lua",
    "luajit",
    "tclsh",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "sed",
    "gsed",
    "pypy",
    "pypy3",
    "make",
    "gmake",
    "alias",
    "vim",
    "vi",
    "nvim",
    "ex",
    "ed",
    "emacs",
    "sqlite3",
    "gdb",
    "lldb",
    "mysql",
    "psql",
];

/// The members of [`TEXT_RUNNERS`] that are program interpreters (not shells): a line with only
/// these is judged as before (raw whole line), since the program text is read by dedicated rules
/// and `print('...')` is data.
const INTERPRETERS: &[&str] = &[
    "perl", "ruby", "node", "nodejs", "deno", "bun", "php", "lua", "luajit", "tclsh", "awk",
    "gawk", "mawk", "nawk", "sed", "gsed", "pypy", "pypy3",
];

/// Words that introduce a program or command string (`sh -c 'STR'`, `git -c alias.x='!STR'`,
/// `find -exec`, `env -S 'STR'`, `git rebase --exec STR`, `git filter-branch --tree-filter STR`).
const PROGRAM_FLAGS: &[&str] = &[
    "-S",
    "-x",
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "--split-string",
    "--exec",
    "--eval",
    "--command",
    "--tree-filter",
    "--index-filter",
    "--msg-filter",
    "--commit-filter",
    "--env-filter",
    "--parent-filter",
    "--tag-name-filter",
    "foreach",
    "for-each-repo",
    "run",
];

/// Absolute-path forms of tools that only read or print data (`/usr/bin/grep`); any other command
/// word with a `/` is a program or script file.
const DATA_BINS: &[&str] = &[
    "git", "rm", "grep", "rg", "egrep", "fgrep", "cat", "echo", "ls", "head", "tail", "tee",
    "printf", "wc", "sort", "uniq", "cut", "tr", "diff", "cmp", "stat", "file", "pwd", "true",
    "false", "test", "date", "basename", "dirname", "readlink", "realpath", "find", "mkdir",
    "touch", "cp", "mv", "ln", "chmod", "tar", "gzip", "curl", "wget", "jq", "cargo", "rustc",
];

/// Commands that only write or print data: a heredoc body feeding them is data, not code.
const HEREDOC_DATA: &[&str] = &[
    "cat", "tee", "echo", "printf", "git", "grep", "rg", "egrep", "fgrep", "head", "tail", "wc",
    "sort", "uniq", "cut", "tr", "diff", "cmp", "ls", "cd", "pwd", "true", "false", "test", "[",
    "mkdir", "touch", "cp", "mv", "date", "jq", "dirname", "basename", "stat", "file", "pushd",
    "popd", "rm",
];

fn is_python(b: &str) -> bool {
    b.strip_prefix("python")
        .is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Could this one command (its words) run a string it was given, or a file it names, as code?
/// `$?` as the command word is a command that cannot be determined.
fn command_may_run_text(words: &[String], with_interp: bool) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    // A plain in-place `s///` on a literal non-code file runs no text (backlog d5cddd53).
    if crate::detect::sed_in_place::is_plain_sed_in_place(words) {
        return false;
    }
    if first == "$?" {
        return true;
    }
    if first.contains('/') && !DATA_BINS.contains(&base_word(first)) {
        return true;
    }
    // `git -c k='STR'`, `git config core.pager 'STR'`: git runs configured strings as commands.
    let git_cfg = base_word(first) == "git" && words.iter().any(|w| w == "-c" || w == "config");
    git_cfg
        || words.iter().enumerate().any(|(i, w)| {
            // `rsync -e 'sh -x'`: a quoted word that starts with a runner runs as one
            let b = base_word(w);
            let head = w.split_whitespace().next().map_or("", base_word);
            let runner =
                |x: &str| TEXT_RUNNERS.contains(&x) && (with_interp || !INTERPRETERS.contains(&x));
            runner(b)
                || runner(head)
                || (with_interp && is_python(b))
                || (i == 0 && matches!(w.as_str(), "." | "./"))
                || PROGRAM_FLAGS.contains(&w.as_str())
                || w.to_ascii_lowercase().starts_with("alias.")
                || w.starts_with('!')
        })
}

/// The listing of the line cannot be trusted at all, so the raw whole line is ALSO judged
/// (exactly as before the listing existed): unreadable; a substitution (`` ` ``, `$(`, `<(`,
/// `>(`) whose inner commands are not listed; a `..` path component (the directory tracking is
/// lexical and a symlink may precede it); a command that may run text ([`command_may_run_text`]);
/// a heredoc feeding anything but a data command.
///
/// Text that is only MENTIONED (a quoted grep pattern, a commit message, a comment, a heredoc
/// body feeding `cat` / `tee` / `git commit -F -`) is not in the listing as a command, so it no
/// longer reaches the word rules: the parser has already told apart what runs from what is data.
fn untrusted(whole: &str, listed: Option<&[DirCmd]>) -> Trust {
    let Some(listed) = listed else {
        return Trust::Shell;
    };
    // A process substitution is not listed as a command run here; a heredoc body that is expanded
    // (unquoted delimiter) holds substitutions the listing does not reach.
    if whole.contains("<(")
        || whole.contains(">(")
        || ((whole.contains('`') || whole.contains("$(")) && has_expanded_heredoc(whole))
    {
        return Trust::Shell;
    }
    // The commands inside a substitution are listed and judged like the others. What is left is
    // its OUTPUT standing as an argument: `git reset "$(echo --hard)"`, `awk "$(...)"` take it as
    // a flag or a program, so only a command that reads its arguments as data may hold one.
    if (whole.contains('`') || whole.contains("$("))
        && listed.iter().any(|c| !output_args_are_data(&c.words))
    {
        return Trust::Shell;
    }
    if listed.iter().any(|c| {
        command_may_run_text(&c.words, false)
            || c.words.iter().any(|w| w.split('/').any(|p| p == ".."))
    }) {
        return Trust::Shell;
    }
    if whole.contains("<<")
        && listed.iter().any(|c| {
            c.words.first().is_some_and(|f| {
                !HEREDOC_DATA.contains(&base_word(f))
                    && !crate::detect::sed_in_place::is_plain_sed_in_place(&c.words)
            })
        })
    {
        return Trust::Shell;
    }
    if listed.iter().any(|c| command_may_run_text(&c.words, true)) {
        return Trust::Interp;
    }
    Trust::Ok
}

/// Commands whose arguments are only data (text to print, a pattern, a path to read), so an
/// argument that is a substitution's output cannot change what they do to the checkout.
const DATA_ARG_COMMANDS: &[&str] = &[
    "echo", "printf", "cat", "grep", "egrep", "fgrep", "rg", "head", "tail", "wc", "sort", "uniq",
    "cut", "tr", "diff", "cmp", "ls", "date", "basename", "dirname", "stat", "file", "test", "[",
    "pwd", "true", "false",
];

/// May this command hold an undetermined word (`$?`: a substitution's output, a variable)?
/// Yes when it has none, when it is a [`DATA_ARG_COMMANDS`] command, or when the word is the value
/// of `git commit|tag|merge|notes -m` / `--message` (a message is data). No otherwise.
fn output_args_are_data(words: &[String]) -> bool {
    if !words.iter().any(|w| w == "$?") {
        return true;
    }
    let Some(first) = words.first() else {
        return true;
    };
    if DATA_ARG_COMMANDS.contains(&base_word(first)) {
        return true;
    }
    base_word(first) == "git"
        && words
            .get(1)
            .is_some_and(|s| matches!(s.as_str(), "commit" | "tag" | "merge" | "notes"))
        && words.iter().enumerate().all(|(i, w)| {
            w != "$?" || (i > 0 && matches!(words[i - 1].as_str(), "-m" | "--message"))
        })
}

/// Does the line hold a heredoc whose body the shell expands (its delimiter is not wholly
/// quoted: `<<EOF`, `<<-EOF`)? Only `<<'EOF'` / `<<"EOF"` / `<<\EOF` are data. A `<<` whose
/// delimiter cannot be read this way counts as expanded (the restrictive side).
fn has_expanded_heredoc(whole: &str) -> bool {
    let mut rest = whole;
    while let Some(at) = rest.find("<<") {
        let after = &rest[at + 2..];
        if let Some(r) = after.strip_prefix('<') {
            rest = r; // `<<<` here-string: its word is judged as a word of the command
            continue;
        }
        let after = after.strip_prefix('-').unwrap_or(after).trim_start();
        let quoted = match after.chars().next() {
            Some(q @ ('\'' | '"')) => after[1..].contains(q),
            Some('\\') => true,
            _ => false,
        };
        if !quoted {
            return true;
        }
        rest = after;
    }
    false
}

/// What [`untrusted`] found. `Interp`: only a program interpreter runs text, judged as before
/// (raw line). `Shell`: shell-like text may run, the line is judged with quotes read as spaces.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trust {
    Ok,
    Interp,
    Shell,
}

/// Must the whole line ALSO be judged against the payload cwd (on top of [`untrusted`])?
/// Repository redirection (`GIT_DIR=`, `--git-dir`, `--work-tree`, `core.worktree`): the words of
/// one command do not say which repository it acts on.
fn redirects_repo(whole: &str) -> bool {
    let lower = whole.to_ascii_lowercase();
    whole.contains("GIT_")
        || lower.contains("--git-dir")
        || lower.contains("--work-tree")
        || lower.contains("core.worktree")
}

/// May a `cd` of the line not have run where the tracking says (it runs in a subshell, may fail
/// or be skipped): pipes, `||`, `&`, groups, and `a && cd d; b`? Every listed command is then
/// ALSO judged in the payload cwd (the commands, not the raw text).
fn dir_uncertain(whole: &str) -> bool {
    let rest = whole
        .replace("&&", " ")
        .replace(">&", " ")
        .replace("&>", " ");
    whole.contains(['|', '(', ')'])
        || rest.contains('&')
        || (whole.contains("&&") && whole.contains([';', '\n']))
}

/// The words of a command as one text for the word rules of `mission.rs`. Whitespace INSIDE a
/// word becomes [`WORD_GAP`], so a quoted argument stays one word (`'rm -rf docs'` is never the
/// three words `rm`, `-rf`, `docs`); `mission.rs` turns it back into a space where a word is a
/// path.
fn join_words(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            w.chars()
                .map(|c| {
                    if c.is_whitespace() {
                        crate::mission::WORD_GAP
                    } else {
                        c
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The raw line for the whole-line judgement: quotes, groups and substitution brackets read as
/// spaces, so text that may be run (a quoted `rm` inside `bash <( ... )`) is seen as the words it
/// would run, not as one quoted word glued to a `)`. Only ever makes the judgement stricter.
fn unquoted(whole: &str) -> String {
    whole
        .chars()
        .map(|c| if "'\"()`{}".contains(c) { ' ' } else { c })
        .collect()
}

impl LineCtx {
    /// The whole command line this context was built from.
    pub(crate) fn whole(&self) -> &str {
        &self.whole
    }

    pub fn new(whole: &str, payload: &str) -> LineCtx {
        LineCtx {
            whole: whole.to_string(),
            words: crate::detect::written_python_literals_blanked(whole)
                .unwrap_or_else(|| whole.to_string()),
            payload: Some(payload.to_string()).filter(|p| !p.is_empty()),
            cell: OnceCell::new(),
            proven: OnceCell::new(),
        }
    }

    fn parsed(&self) -> &Parsed {
        self.cell.get_or_init(|| {
            let listed = commands_with_dirs(&self.words, self.payload.as_deref());
            let trust = untrusted(&self.words, listed.as_deref());
            let untrusted = trust != Trust::Ok;
            let shellish = trust == Trust::Shell;
            let fallback = untrusted || redirects_repo(&self.whole);
            let uncertain = dir_uncertain(&self.whole) && !self.proven();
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
                if uncertain {
                    let p = self.payload.clone();
                    if !dirs.contains(&p) {
                        dirs.push(p);
                    }
                }
                cmds.push(LCmd {
                    text: join_words(&words),
                    dirs,
                });
            }
            // Each recursive `rm` of the line that has an unquoted pattern operand, as the words
            // were typed (the listing holds `$?` there), with the directories it may run in.
            // Read from the parsed command only, so text that mentions an `rm` never matches.
            let mut rm_pattern: Vec<(String, Vec<Option<String>>)> = Vec::new();
            for c in listed.iter().filter(|c| {
                c.words.first().is_some_and(|w| base_word(w) == "rm")
                    && c.raws.len() == c.words.len()
                    && c.words
                        .iter()
                        .zip(&c.raws)
                        .any(|(w, r)| w == "$?" || zsh_pattern_spelling(r))
            }) {
                rm_pattern.push((
                    c.raws.join(" "),
                    dir_candidates(c.dir.as_deref(), self.payload.as_deref()),
                ));
            }
            Parsed {
                cmds,
                fallback,
                shellish,
                untrusted,
                rm_pattern,
            }
        })
    }

    /// The raw line as the whole-line judgement reads it.
    fn judged_text(&self, p: &Parsed) -> String {
        if p.shellish {
            unquoted(&self.words)
        } else {
            self.words.clone()
        }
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
            || (p.fallback
                && !self.proven()
                && whole(&self.judged_text(p), self.payload.as_deref()))
    }

    /// `f` on the words as typed of each `rm` command that has an unquoted pattern operand (see
    /// [`Parsed::rm_pattern`]).
    pub(crate) fn any_rm_pattern(&self, f: impl Fn(&str, Option<&str>) -> bool) -> bool {
        if !self.relevant() {
            return false;
        }
        let p = self.parsed();
        p.rm_pattern
            .iter()
            .any(|(text, dirs)| dirs.iter().any(|d| f(text, d.as_deref())))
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
            return f(&self.judged_text(p), self.payload.as_deref());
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
