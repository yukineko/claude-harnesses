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
//! they read the statements of the line, wherever they sit (nesting is
//! ignored on purpose), and judge the VALUE. Whether a word IS an assignment
//! is decided by the real parser (`AssignmentWord` nodes), so a quoted
//! `"GIT_DIR=$x"` argument is not one; an unparsable statement is read as text.
//!
//! * `GIT-ENV` — an assignment of a name of [`ENV_ROWS`] (`GIT_WORK_TREE`,
//!   `GIT_DIR`, `GIT_COMMON_DIR`, `GIT_INDEX_FILE`, `GIT_CONFIG_*`; an
//!   `export`, a prefix assignment, a plain assignment, a nested script's — all
//!   the same node), a `printf -v` / `read` of one of the names, or the same in a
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

/// An environment-variable name pattern of [`ENV_ROWS`].
enum EnvName {
    Exact(&'static str),
    Prefix(&'static str),
}

/// What an assignment of a [`ENV_ROWS`] name must be for the row to hit.
enum EnvPolicy {
    /// The value is a path / repository: a non-static value is Deny, a static
    /// one is judged as `NAME=V git rm …` is judged.
    PathProbe,
    /// Any assignment is Deny: the value feeds git config the line does not
    /// spell (`GIT_CONFIG_COUNT` / `_KEY_n` / `_VALUE_n` can set
    /// `core.worktree`, an alias, `core.hooksPath`).
    Always,
    /// A config FILE: only `/dev/null` is known to hold nothing; any other
    /// value is Deny (the file's content decides what git is made to do).
    NullOnly,
    /// A known switch that moves nothing (`GIT_CONFIG_NOSYSTEM=1`).
    Inert,
}

/// Git environment rows (data); the first row whose name matches decides.
const ENV_ROWS: &[(EnvName, EnvPolicy)] = &[
    (EnvName::Exact("GIT_WORK_TREE"), EnvPolicy::PathProbe),
    (EnvName::Exact("GIT_DIR"), EnvPolicy::PathProbe),
    (EnvName::Exact("GIT_COMMON_DIR"), EnvPolicy::PathProbe),
    (EnvName::Exact("GIT_INDEX_FILE"), EnvPolicy::PathProbe),
    (EnvName::Exact("GIT_CONFIG_NOSYSTEM"), EnvPolicy::Inert),
    (EnvName::Exact("GIT_CONFIG_NOGLOBAL"), EnvPolicy::Inert),
    (EnvName::Exact("GIT_CONFIG_GLOBAL"), EnvPolicy::NullOnly),
    (EnvName::Exact("GIT_CONFIG_SYSTEM"), EnvPolicy::NullOnly),
    (EnvName::Exact("GIT_CONFIG_COUNT"), EnvPolicy::Always),
    (EnvName::Prefix("GIT_CONFIG_KEY_"), EnvPolicy::Always),
    (EnvName::Prefix("GIT_CONFIG_VALUE_"), EnvPolicy::Always),
    (EnvName::Prefix("GIT_CONFIG"), EnvPolicy::Always),
];

/// The [`ENV_ROWS`] row of `name`, with the name it matched.
fn env_row_of(name: &str) -> Option<&EnvPolicy> {
    ENV_ROWS.iter().find_map(|(pat, pol)| {
        let hit = match pat {
            EnvName::Exact(n) => name == *n,
            EnvName::Prefix(p) => name.starts_with(p),
        };
        hit.then_some(pol)
    })
}

/// The words of `text`, grouped by statement, exactly as written (quotes
/// kept). Separators are `; & | ( ) { }`, a newline and a backtick wherever
/// they stand.
fn raw_statements(text: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<Vec<String>>| {
        if !cur.is_empty() {
            if let Some(last) = out.last_mut() {
                last.push(cur.clone());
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

/// Statements with each word's edge quotes removed.
fn statements(text: &str) -> Vec<Vec<String>> {
    raw_statements(text)
        .into_iter()
        .map(|st| trimmed_words(&st))
        .filter(|st| !st.is_empty())
        .collect()
}

fn trimmed_words(raw: &[String]) -> Vec<String> {
    raw.iter()
        .map(|w| w.trim_matches(|c| c == '\'' || c == '"' || c == '\\'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Largest statement handed to the parser.
const MAX_PARSED_STATEMENT_BYTES: usize = 8 * 1024;

/// The assignment words of one statement, read from the real parser's nodes
/// (`CommandPrefixOrSuffixItem::AssignmentWord`): a word that opens with an
/// unquoted `NAME=` is one, `"GIT_DIR=$x"` / `'GIT_DIR=x'` is an argument.
/// `None` when the statement cannot be parsed — the caller then reads the
/// words textually, which can only add objections.
fn parsed_assignment_words(raw: &[String]) -> Option<Vec<String>> {
    use brush_parser::ast::{Command, CommandPrefixOrSuffixItem as Item};
    let text = raw.join(" ");
    if text.len() > MAX_PARSED_STATEMENT_BYTES {
        return None;
    }
    let options = brush_parser::ParserOptions::default();
    let program = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        brush_parser::Parser::new(text.as_bytes(), &options).parse_program()
    }))
    .ok()?
    .ok()?;
    let mut out = Vec::new();
    for list in &program.complete_commands {
        for item in &list.0 {
            for (_, pipeline) in item.0.iter() {
                for cmd in &pipeline.seq {
                    // A statement holds no `; & | ( ) { }`, so only simple
                    // commands can occur; anything else is unparsed shape.
                    let Command::Simple(s) = cmd else {
                        return None;
                    };
                    let prefix = s.prefix.iter().flat_map(|p| p.0.iter());
                    let suffix = s.suffix.iter().flat_map(|p| p.0.iter());
                    for it in prefix.chain(suffix) {
                        if let Item::AssignmentWord(_, w) = it {
                            out.push(w.value.clone());
                        }
                    }
                }
            }
        }
    }
    Some(out)
}

/// `NAME=VALUE` of a [`ENV_ROWS`] name: `(name, policy, raw value)`.
fn env_assignment(w: &str) -> Option<(&str, &EnvPolicy, &str)> {
    let (name, value) = w.split_once('=')?;
    env_row_of(name).map(|pol| (name, pol, value))
}

/// Judge one assignment of an [`ENV_ROWS`] name by its policy.
fn judge_assignment(
    name: &str,
    policy: &EnvPolicy,
    raw_value: &str,
    scope: &SafeRoots,
    judge: &dyn Fn(&str) -> Decision,
) -> Option<Decision> {
    let v = strip_quotes(raw_value);
    let unfixed = |why: &str| {
        Some(Decision::deny(format!(
            "{name} is assigned {why} ({name}={raw_value}) — it moves the work tree / repository / \
git config of every later git command, so blastguard refuses to guess where it points"
        )))
    };
    match policy {
        EnvPolicy::Inert => None,
        EnvPolicy::Always => unfixed("a value that feeds git config the line does not spell"),
        EnvPolicy::NullOnly if v == "/dev/null" => None,
        EnvPolicy::NullOnly => unfixed("a config file whose content the line does not spell"),
        EnvPolicy::PathProbe if !static_literal(&v) => {
            unfixed("a value the command text does not fix")
        }
        EnvPolicy::PathProbe => probe_deny(name, &v, scope, judge),
    }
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
    for raw in raw_statements(text) {
        let st = trimmed_words(&raw);
        let head = st.first().map(String::as_str).unwrap_or_default();
        // Assignments: the parser's nodes; unparsable → every word read as
        // text (can only add objections).
        let assigned = parsed_assignment_words(&raw).unwrap_or_else(|| st.clone());
        for w in &assigned {
            if let Some((name, policy, value)) = env_assignment(w) {
                if let Some(d) = judge_assignment(name, policy, value, scope, judge) {
                    return Some(d);
                }
            }
        }
        for (i, w) in st.iter().enumerate() {
            if env_row_of(w).is_some_and(|p| !matches!(p, EnvPolicy::Inert))
                && (head == "read" || st.get(i.wrapping_sub(1)).is_some_and(|p| p == "-v"))
            {
                return Some(Decision::deny(format!(
                    "{w} is assigned from a command's output (printf -v / read) — it moves the work \
tree / repository / git config of every later git command, so blastguard refuses to guess where it points"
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

/// `git config` flags that make the call a read or a removal, not a write.
const NOT_A_WRITE_FLAGS: &[&str] = &[
    "--get",
    "--get-all",
    "--get-regexp",
    "--list",
    "-l",
    "--get-urlmatch",
    "--unset",
    "--unset-all",
    "--remove-section",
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
        let not_a_write = args.iter().any(|a| NOT_A_WRITE_FLAGS.contains(&a.as_str()));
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
        // `git config KEY` with no value is a read of KEY, not a write.
        let Some(value) = pos.get(1).map(String::as_str) else {
            continue;
        };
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
