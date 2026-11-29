//! Range-Deny rows for the git environment / git config of a command line
//! (backlog 5ab1661f, user ruling 2026-11-30: "when an area keeps yielding
//! holes, range-Deny the whole range as ONE row").
//!
//! The per-construct tracking in `static_bindings::inject_exported_git_env`
//! and `git_line_words::apply_same_line_config` follows `export NAME=V; git …`
//! and `git config … && git …` for the spellings it knows. Every other way to
//! put the same value in front of a later `git` (a `case` arm, `printf -v`,
//! `GIT_WORK_TREE=V export GIT_WORK_TREE`, `unset -f`, a sourced file,
//! `find -exec`, a heredoc body, a function wrapper, `bash -c`, a subshell,
//! `xargs`) was a separate hole. The two rows below do not follow any of those:
//! they read the WORDS of the line, wherever they sit (quotes and nesting are
//! ignored on purpose), and judge the VALUE.
//!
//! * `GIT-ENV` — a word `GIT_WORK_TREE=V` / `GIT_DIR=V` (an `export`, a
//!   prefix assignment, a plain assignment, a nested script's — all the same
//!   word), a `printf -v` / `read` of one of the two names, or the same in a
//!   FILE the line sources (`. FILE`, `source FILE`; read when it is a
//!   literal, readable path). `V` that is not a static literal is Deny. A
//!   static literal is judged as the command-prefix form
//!   `NAME=V git rm -q -f settings.json` is judged; a Deny or an Ask of that
//!   probe is this row's Deny. A sourced file that is not a literal, readable
//!   path (or is over 64 KiB) is NOT read and draws no objection from this row.
//! * `GIT-CONFIG` — a `git config` write that matches a row of
//!   [`CONFIG_ROWS`] (`core.worktree` with a non-static value, `include.path`,
//!   `core.hooksPath`, a `!` or destructive alias, …; any scope flag, `set`
//!   subcommand or `-f FILE`), followed on the same line by another `git`
//!   command (any nesting), is Deny. `--unset` / reads are not writes.
//!
//! Both rows are raise-only: they return a Deny or nothing, never an Allow.

use std::cell::Cell;

use harness_core::verdict::Determination;

use crate::model::Decision;
use crate::scope::SafeRoots;

thread_local! {
    /// Set while a row judges its synthetic `NAME=V git rm …` line, so the row
    /// does not re-enter itself on the probe.
    static IN_PROBE: Cell<bool> = const { Cell::new(false) };
}

/// Largest sourced file read.
const MAX_SOURCED_BYTES: u64 = 64 * 1024;

const ENV_NAMES: &[&str] = &["GIT_WORK_TREE", "GIT_DIR"];

/// The words of `text`, grouped by statement. Separators are `; & | ( ) { }`,
/// a newline and a backtick wherever they stand; each word has its edge quotes
/// removed.
fn statements(text: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<Vec<String>>| {
        if !cur.is_empty() {
            let w = cur.trim_matches(|c| c == '\'' || c == '"' || c == '\\');
            if !w.is_empty() {
                if let Some(last) = out.last_mut() {
                    last.push(w.to_string());
                }
            }
            cur.clear();
        }
    };
    for ch in text.chars() {
        match ch {
            ';' | '&' | '|' | '(' | ')' | '{' | '}' | '\n' | '`' => {
                flush(&mut cur, &mut out);
                out.push(Vec::new());
            }
            c if c.is_whitespace() => flush(&mut cur, &mut out),
            c => cur.push(c),
        }
    }
    flush(&mut cur, &mut out);
    out.retain(|s| !s.is_empty());
    out
}

fn strip_quotes(v: &str) -> String {
    v.chars().filter(|c| !matches!(c, '\'' | '"')).collect()
}

/// A value the text alone fixes: no expansion, glob or brace, `~` only as a
/// leading `~/`.
fn static_literal(v: &str) -> bool {
    !v.is_empty()
        && !v.contains(['$', '`', '*', '?', '[', ']', '{', '}', '\\', '!'])
        && (!v.contains('~') || v.starts_with("~/") && v.matches('~').count() == 1)
}

fn is_git_word(w: &str) -> bool {
    w == "git" || w.ends_with("/git")
}

fn env_assignment(w: &str) -> Option<(&'static str, &str)> {
    ENV_NAMES.iter().find_map(|n| {
        w.strip_prefix(n)
            .and_then(|r| r.strip_prefix('='))
            .map(|v| (*n, v))
    })
}

fn probe_deny(
    name: &str,
    value: &str,
    scope: &SafeRoots,
    judge: &dyn Fn(&str) -> Decision,
) -> Option<Decision> {
    let v = match value.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", scope.home_real()?.trim_end_matches('/')),
        None => value.to_string(),
    };
    if v.contains(' ') {
        return None;
    }
    let was = IN_PROBE.with(|p| p.replace(true));
    let d = judge(&format!("{name}={v} git rm -q -f settings.json"));
    IN_PROBE.with(|p| p.set(was));
    // Range-Deny: an Ask on the probe is a refusal to guess, and the row
    // resolves it to Deny like the rest of the range.
    d.is_blocking().then(|| d.hardened())
}

fn env_row(
    text: &str,
    scope: &SafeRoots,
    judge: &dyn Fn(&str) -> Decision,
    depth: u8,
) -> Option<Decision> {
    for st in statements(text) {
        let head = st.first().map(String::as_str).unwrap_or_default();
        for (i, w) in st.iter().enumerate() {
            if let Some((name, raw)) = env_assignment(w) {
                let v = strip_quotes(raw);
                if !static_literal(&v) {
                    return Some(Decision::deny(format!(
                        "{name} is assigned a value the command text does not fix ({w}) — it moves \
the work tree / repository of every later git command, so blastguard refuses to guess where it points"
                    )));
                }
                if let Some(d) = probe_deny(name, &v, scope, judge) {
                    return Some(d);
                }
            } else if ENV_NAMES.contains(&w.as_str())
                && (head == "read" || st.get(i.wrapping_sub(1)).is_some_and(|p| p == "-v"))
            {
                return Some(Decision::deny(format!(
                    "{w} is assigned from a command's output (printf -v / read) — it moves the work \
tree / repository of every later git command, so blastguard refuses to guess where it points"
                )));
            }
        }
        if depth == 0 && matches!(head, "." | "source") {
            if let Some(d) = sourced_file(st.get(1), scope, judge) {
                return Some(d);
            }
        }
    }
    None
}

fn sourced_file(
    word: Option<&String>,
    scope: &SafeRoots,
    judge: &dyn Fn(&str) -> Decision,
) -> Option<Decision> {
    let w = strip_quotes(word?);
    if !static_literal(&w) {
        return None;
    }
    let path = match w.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", scope.home_real()?.trim_end_matches('/')),
        None => w,
    };
    match harness_core::boundary::read_to_string(std::path::Path::new(&path)) {
        // Absent: the shell fails on it, nothing is sourced.
        Determination::Known(None) => None,
        Determination::Known(Some(body)) if body.len() as u64 <= MAX_SOURCED_BYTES => {
            env_row(&body, scope, judge, 1)
        }
        // Over the cap: not read, no objection (documented above).
        Determination::Known(Some(_)) => None,
        // The file exists but cannot be read: what it exports is undetermined.
        Determination::Undetermined(_) => Some(Decision::deny(format!(
            "`. {path}` sources a file blastguard cannot read — it may export GIT_WORK_TREE / GIT_DIR, \
so it refuses to guess"
        ))),
    }
}

/// `Some(index of the first non-option word after git)` when `st[at]` is git.
fn git_subcommand(st: &[String], at: usize) -> Option<usize> {
    let mut i = at + 1;
    while i < st.len() {
        let w = st[i].as_str();
        if !w.starts_with('-') {
            return Some(i);
        }
        i += if matches!(w, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace") {
            2
        } else {
            1
        };
    }
    None
}

/// A config key pattern of [`CONFIG_ROWS`].
enum KeyPat {
    Exact(&'static str),
    Prefix(&'static str),
}

impl KeyPat {
    fn matches(&self, key: &str) -> bool {
        match self {
            KeyPat::Exact(k) => key == *k,
            KeyPat::Prefix(p) => key.starts_with(p),
        }
    }
}

/// What the written value must be for a [`CONFIG_ROWS`] row to hit.
enum ValueRow {
    Any,
    /// Not a static literal (a glob, an expansion, empty).
    NotStatic,
    /// A `!` shell alias, or an alias naming a destructive git word.
    ShellOrDestructive,
}

/// GIT-CONFIG rows (data): `git config` keys whose written value redirects git
/// (`core.worktree`, `include.path`, `core.hooksPath`) or makes it run a
/// command the line does not spell. A row hits a write that a later `git` of
/// the same line then reads.
const CONFIG_ROWS: &[(KeyPat, ValueRow)] = &[
    (KeyPat::Exact("core.worktree"), ValueRow::NotStatic),
    (KeyPat::Exact("include.path"), ValueRow::Any),
    (KeyPat::Prefix("includeif."), ValueRow::Any),
    (KeyPat::Exact("core.hookspath"), ValueRow::Any),
    (KeyPat::Exact("core.fsmonitor"), ValueRow::Any),
    (KeyPat::Exact("core.sshcommand"), ValueRow::Any),
    (KeyPat::Prefix("alias."), ValueRow::ShellOrDestructive),
];

/// Git words an alias value must not name for the alias to stay unremarkable.
const DESTRUCTIVE_GIT_WORDS: &[&str] = &[
    "reset",
    "clean",
    "checkout",
    "restore",
    "rm",
    "rebase",
    "push",
    "stash",
    "switch",
    "revert",
    "gc",
    "prune",
    "update-ref",
    "worktree",
    "branch",
    "tag",
    "filter-branch",
    "--hard",
    "--force",
    "-f",
];

fn config_row(text: &str) -> Option<Decision> {
    let sts = statements(text);
    let mut flagged: Option<String> = None;
    for st in &sts {
        let Some(at) = st.iter().position(|w| is_git_word(w)) else {
            continue;
        };
        let sub = git_subcommand(st, at);
        let is_config = sub.is_some_and(|s| st[s] == "config");
        if let Some(reason) = &flagged {
            if !is_config {
                return Some(Decision::deny(reason.clone()));
            }
            continue;
        }
        let Some(s) = sub.filter(|_| is_config) else {
            continue;
        };
        let args = &st[s + 1..];
        let not_a_write = args.iter().any(|a| {
            matches!(
                a.as_str(),
                "--get"
                    | "--get-all"
                    | "--get-regexp"
                    | "--list"
                    | "-l"
                    | "--get-urlmatch"
                    | "--unset"
                    | "--unset-all"
                    | "--remove-section"
            )
        });
        if not_a_write {
            continue;
        }
        // `key value` positionals; the file word of `-f` / `--file` and the
        // subcommand word of `git config set` are not part of them.
        let mut pos: Vec<String> = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if matches!(a.as_str(), "-f" | "--file") {
                it.next();
            } else if !a.starts_with('-') && !matches!(a.as_str(), "set" | "add" | "replace-all") {
                pos.push(strip_quotes(a));
            }
        }
        let key = pos.first().map(|k| k.to_ascii_lowercase());
        let value = pos.get(1).map(String::as_str).unwrap_or_default();
        let hit = key.as_deref().is_some_and(|k| {
            // Rows (data): (key matches, value matches) of a write that
            // redirects git or makes it run what the line does not spell.
            CONFIG_ROWS.iter().any(|(kp, vp)| {
                kp.matches(k)
                    && match vp {
                        ValueRow::Any => true,
                        ValueRow::NotStatic => !static_literal(value),
                        ValueRow::ShellOrDestructive => {
                            value.starts_with('!')
                                || value
                                    .split_whitespace()
                                    .any(|w| DESTRUCTIVE_GIT_WORDS.contains(&w))
                        }
                    }
            })
        });
        if hit {
            flagged = Some(
                "git config writes a value that redirects git or makes it run something the line \
does not spell (core.worktree / include.path / hooksPath / a shell or destructive alias), and a later \
git command of the same line reads it — blastguard refuses to follow what that config makes git do"
                    .to_string(),
            );
        }
    }
    None
}

/// The GIT-ENV and GIT-CONFIG rows over `text` (the line after static
/// bindings were resolved). `judge` judges a command line like the hook does.
pub(super) fn range_deny(
    text: &str,
    scope: &SafeRoots,
    judge: &dyn Fn(&str) -> Decision,
) -> Option<Decision> {
    if IN_PROBE.with(Cell::get) {
        return None;
    }
    if text.contains("GIT_") || text.contains("source") || text.contains(". ") {
        if let Some(d) = env_row(text, scope, judge, 0) {
            return Some(d);
        }
    }
    if text.contains("config") && text.contains("git") {
        return config_row(text);
    }
    None
}
