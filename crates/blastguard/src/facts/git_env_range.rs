//! git 環境 / git config の range 判定に使う事実抽出 (C2 GitEnvRange、
//! docs/specs/blastguard-declarative-rules.md §4 / §10、ユーザー裁定 2026-12-02
//! 「判定は全部ルール、解析は lib」)。
//!
//! バックログ 5ab1661f (ユーザー裁定 2026-11-30: 「穴が出続ける領域は範囲ごと 1 行で
//! 拒否する」) の 2 つの行を、ここでは**事実だけ**にする。結論 (Deny と理由) は
//! `rules/git_env_range.toml` が持つ。
//!
//! 行のどの文でも (入れ子は意図して無視する)、次のどれかを観測した事実を 1 つ返す
//! ([`class`])。先に見つかった 1 つだけを返す。
//!
//! * GIT-ENV — [`ENV_ROWS`] の名前 (`GIT_WORK_TREE` / `GIT_DIR` / `GIT_COMMON_DIR` /
//!   `GIT_INDEX_FILE` / `GIT_CONFIG_*`) への代入 (`export`・前置代入・単なる代入・入れ子の
//!   スクリプトの代入はどれも同じ AST ノード)、`printf -v` / `read` による同名の代入、
//!   行が source する FILE (`. FILE` / `source FILE`。リテラルで読めるパスのときに読む)
//!   の中の同じもの。代入かどうかは本物のパーサ (`AssignmentWord` ノード) が決めるので、
//!   引用符付きの `"GIT_DIR=$x"` は引数であって代入ではない。パースできない文は
//!   テキストとして読む (異議が増える側)。静的リテラルの値は前置形
//!   `NAME=V git rm -q -f settings.json` と同じ解析 (probe) にかけ、その解析がブロックした
//!   ことを事実にする。source は入れ子を深さ 8 まで追う。在るが読めない FILE・64 KiB 超・
//!   深さ超過は判定不能として異議 (Deny) にする。相対パスの FILE と、手元に無い (不在の)
//!   FILE は、行に read-only でない git サブコマンドがあるときだけ異議にする。
//! * GIT-CONFIG — [`CONFIG_ROWS`] に当たる `git config` の書き込み (`core.worktree` の
//!   非静的な値、`include.path`、`core.hooksPath`、`!` や破壊的な alias など。スコープ
//!   フラグ・`set`・`-f FILE` を問わない) のあとに、同じ行で別の `git` コマンドが続く。
//!   `--unset` と読み取りは書き込みではない。ただし値の無い `git config core.worktree`
//!   は範囲ごと観測する (読みたいときは `--get`)。
//!
//! 事実は上げる方向にしか働かない (事実が無いことは判定ではなく、他の判定を妨げない)。

use harness_core::verdict::Determination;

/// 観測した事実の語。1 つの事実にちょうど 1 つ載る。
pub mod class {
    /// `GIT_WORK_TREE` / `GIT_DIR` / … に、テキストが固定しない値が代入された。
    pub const NONSTATIC_VALUE: &str = "nonstatic_value";
    /// `GIT_CONFIG_COUNT` / `_KEY_n` / `_VALUE_n` / 内容を行が示さない config ファイルが代入された。
    pub const CONFIG_INJECT: &str = "config_inject";
    /// 上記の名前が `read` / `printf -v` で代入された。
    pub const READ_ASSIGNED: &str = "read_assigned";
    /// `. FILE` の FILE は在るが読めない (何を export するか不明)。
    pub const UNREADABLE_SOURCE: &str = "unreadable_source";
    /// `~/` で始まる値 (GIT_DIR / GIT_WORK_TREE / `. ~/FILE`) だが home が不明で展開できない (判定不能)。
    pub const HOME_UNKNOWN: &str = "home_unknown";
    /// `git config` が git を動かす値を書き、同じ行の後続の git がそれを読む。
    pub const CONFIG_WRITE: &str = "config_write";
    /// 静的な値を前置形で解析 (probe) したところ、解析がブロックした。
    pub const PROBE_REFUSED: &str = "probe_refused";
}

/// 1 つの行について観測した事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitEnvRangeFacts {
    /// 観測した事実の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 観測した対象についての理由文 (名前・値・パスを含む)。ルールの reason の
    /// `{git_env_range.detail}` に入る。`config_write` は固定文でルール側が持つので空。
    pub detail: String,
}

fn found(word: &'static str, detail: String) -> GitEnvRangeFacts {
    GitEnvRangeFacts {
        classes: vec![word.to_string()],
        detail,
    }
}

/// 静的な値の probe。引数は `NAME=V git rm -q -f settings.json` 形の行で、その行を
/// 実際の解析にかけて、ブロックされたときだけその理由文を返す。
pub type Probe<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Largest sourced file read.
const MAX_SOURCED_BYTES: u64 = 64 * 1024;

/// Deepest `.`/`source` chain followed (a cycle ends here too).
const MAX_SOURCE_DEPTH: u8 = 8;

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

/// Does the line run a git command that can change a work tree or repository
/// (any subcommand outside the read-only list, or a subcommand that cannot be
/// read)? Only then does an undeterminable sourced file (relative path, absent
/// at hook time) matter: what it exports moves where that git writes.
fn git_may_write_on_line(text: &str) -> bool {
    const READ_ONLY: &[&str] = &[
        "status",
        "log",
        "diff",
        "show",
        "rev-parse",
        "ls-files",
        "ls-tree",
        "blame",
        "describe",
        "shortlog",
        "cat-file",
        "rev-list",
        "version",
        "help",
    ];
    statements(text).iter().any(|st| {
        st.iter().enumerate().any(|(at, w)| {
            is_git_word(w)
                && git_subcommand(st, at).map_or(true, |i| !READ_ONLY.contains(&st[i].as_str()))
        })
    })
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

/// Observe one assignment of an [`ENV_ROWS`] name by its policy.
fn observe_assignment(
    name: &str,
    policy: &EnvPolicy,
    raw_value: &str,
    home: Option<&str>,
    probe: Probe<'_>,
) -> Option<GitEnvRangeFacts> {
    let v = strip_quotes(raw_value);
    let unfixed = |word: &'static str, why: &str| {
        Some(found(
            word,
            format!(
                "{name} is assigned {why} ({name}={raw_value}) — it moves the work tree / repository / \
git config of every later git command, so blastguard refuses to guess where it points"
            ),
        ))
    };
    match policy {
        EnvPolicy::Inert => None,
        EnvPolicy::Always => unfixed(
            class::CONFIG_INJECT,
            "a value that feeds git config the line does not spell",
        ),
        EnvPolicy::NullOnly if v == "/dev/null" => None,
        EnvPolicy::NullOnly => unfixed(
            class::CONFIG_INJECT,
            "a config file whose content the line does not spell",
        ),
        EnvPolicy::PathProbe if !static_literal(&v) => unfixed(
            class::NONSTATIC_VALUE,
            "a value the command text does not fix",
        ),
        EnvPolicy::PathProbe => {
            // A quoted `~` is a literal relative path (`./~/x`), not home.
            let quoted = raw_value.starts_with(['"', '\'']);
            let lit;
            let value = if quoted && v.starts_with("~/") {
                lit = format!("./{v}");
                lit.as_str()
            } else {
                v.as_str()
            };
            probe_refusal(name, value, home, probe)
        }
    }
}

fn probe_refusal(
    name: &str,
    value: &str,
    home: Option<&str>,
    probe: Probe<'_>,
) -> Option<GitEnvRangeFacts> {
    let v = match value.strip_prefix("~/") {
        Some(rest) => match home {
            Some(h) => format!("{}/{rest}", h.trim_end_matches('/')),
            None => {
                return Some(found(
                    class::HOME_UNKNOWN,
                    format!(
                        "{name}={value} starts with `~/` but the home directory is unknown, so where it points \
cannot be determined — blastguard refuses to guess"
                    ),
                ))
            }
        },
        None => value.to_string(),
    };
    if v.contains(' ') {
        return None;
    }
    probe(&format!("{name}={v} git rm -q -f settings.json"))
        .map(|reason| found(class::PROBE_REFUSED, reason))
}

fn env_row(
    text: &str,
    home: Option<&str>,
    probe: Probe<'_>,
    depth: u8,
    git_on_line: bool,
) -> Option<GitEnvRangeFacts> {
    for raw in raw_statements(text) {
        let st = trimmed_words(&raw);
        let head = st.first().map(String::as_str).unwrap_or_default();
        // Assignments: the parser's nodes; unparsable → every word read as
        // text (can only add objections).
        let assigned = parsed_assignment_words(&raw).unwrap_or_else(|| st.clone());
        for w in &assigned {
            if let Some((name, policy, value)) = env_assignment(w) {
                if let Some(f) = observe_assignment(name, policy, value, home, probe) {
                    return Some(f);
                }
            }
        }
        for (i, w) in st.iter().enumerate() {
            if env_row_of(w).is_some_and(|p| !matches!(p, EnvPolicy::Inert))
                && (head == "read" || st.get(i.wrapping_sub(1)).is_some_and(|p| p == "-v"))
            {
                return Some(found(
                    class::READ_ASSIGNED,
                    format!(
                        "{w} is assigned from a command's output (printf -v / read) — it moves the work \
tree / repository / git config of every later git command, so blastguard refuses to guess where it points"
                    ),
                ));
            }
        }
        // `source` / `.` may sit behind prefix assignments and the
        // `builtin` / `command` wrappers.
        let at = st
            .iter()
            .position(|w| !(matches!(w.as_str(), "builtin" | "command") || is_assignment_word(w)))
            .unwrap_or(st.len());
        if matches!(st.get(at).map(String::as_str), Some("." | "source")) {
            if let Some(f) = sourced_file(st.get(at + 1), home, probe, depth, git_on_line) {
                return Some(f);
            }
        }
    }
    None
}

/// `NAME=value` with an identifier `NAME`.
fn is_assignment_word(w: &str) -> bool {
    w.split_once('=').is_some_and(|(n, _)| {
        !n.is_empty()
            && !n.starts_with(|c: char| c.is_ascii_digit())
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn sourced_file(
    word: Option<&String>,
    home: Option<&str>,
    probe: Probe<'_>,
    depth: u8,
    git_on_line: bool,
) -> Option<GitEnvRangeFacts> {
    let w = strip_quotes(word?);
    // A sourced file may itself source another; the chain is followed up to
    // MAX_SOURCE_DEPTH (a cycle ends there too). Past it, what the chain
    // exports is undetermined, which is an objection, not "nothing".
    if depth >= MAX_SOURCE_DEPTH {
        return Some(found(
            class::UNREADABLE_SOURCE,
            format!(
                "`. {w}` is more than {MAX_SOURCE_DEPTH} source levels deep — what the chain exports \
(GIT_WORK_TREE / GIT_DIR) cannot be determined, so blastguard refuses to guess"
            ),
        ));
    }
    if !static_literal(&w) {
        // The text does not fix which file is sourced: undetermined, not "nothing".
        return Some(found(
            class::NONSTATIC_VALUE,
            format!(
                "`. {w}` sources a path the command text does not fix — it may export GIT_WORK_TREE / GIT_DIR, \
so blastguard refuses to guess"
            ),
        ));
    }
    let path = match w.strip_prefix("~/") {
        Some(rest) => match home {
            Some(h) => format!("{}/{rest}", h.trim_end_matches('/')),
            None => {
                return Some(found(
                    class::HOME_UNKNOWN,
                    format!(
                        "`. {w}` sources a `~/` file but the home directory is unknown, so what it exports \
cannot be determined — blastguard refuses to guess"
                    ),
                ))
            }
        },
        None => w,
    };
    // A relative path is read against a cwd this text does not fix (a `cd` on
    // the line, a subshell): with a git command on the line, which file is
    // sourced is undetermined.
    if git_on_line && !path.starts_with('/') {
        return Some(found(
            class::UNREADABLE_SOURCE,
            format!(
                "`. {path}` sources a relative path —which file that is depends on a working directory the \
command text does not fix, and it may export GIT_WORK_TREE / GIT_DIR, so blastguard refuses to guess"
            ),
        ));
    }
    match harness_core::boundary::read_to_string(std::path::Path::new(&path)) {
        // Absent: with a git command on the line the file may be created
        // before it is sourced, so what it exports is undetermined.
        Determination::Known(None) if git_on_line => Some(found(
            class::UNREADABLE_SOURCE,
            format!(
                "`. {path}` sources a file that does not exist when blastguard looks — it may be created \
before it runs and export GIT_WORK_TREE / GIT_DIR, so blastguard refuses to guess"
            ),
        )),
        Determination::Known(None) => None,
        Determination::Known(Some(body)) if body.len() as u64 <= MAX_SOURCED_BYTES => {
            env_row(&body, home, probe, depth + 1, git_on_line)
        }
        // Over the cap: not read, so what it exports is undetermined.
        Determination::Known(Some(_)) => Some(found(
            class::UNREADABLE_SOURCE,
            format!(
                "`. {path}` sources a file over {MAX_SOURCED_BYTES} bytes, which blastguard does not read — \
it may export GIT_WORK_TREE / GIT_DIR, so it refuses to guess"
            ),
        )),
        // The file exists but cannot be read: what it exports is undetermined.
        Determination::Undetermined(_) => Some(found(
            class::UNREADABLE_SOURCE,
            format!(
                "`. {path}` sources a file blastguard cannot read — it may export GIT_WORK_TREE / GIT_DIR, \
so it refuses to guess"
            ),
        )),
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

fn config_row(text: &str) -> Option<GitEnvRangeFacts> {
    let sts = statements(text);
    let mut flagged = false;
    for st in &sts {
        let Some(at) = st.iter().position(|w| is_git_word(w)) else {
            continue;
        };
        let sub = git_subcommand(st, at);
        let is_config = sub.is_some_and(|s| st[s] == "config");
        if flagged {
            if !is_config {
                return Some(found(class::CONFIG_WRITE, String::new()));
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
        // `git config KEY` with no value is a read of KEY, not a write — except
        // `core.worktree`, whose bare read is range-observed as a whole
        // (backlog 5ab1661f ruling; the read stays available as `--get`).
        let Some(value) = pos.get(1).map(String::as_str) else {
            if key.as_deref() == Some("core.worktree") {
                flagged = true;
            }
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
            flagged = true;
        }
    }
    None
}

/// The GIT-ENV and GIT-CONFIG facts over `text` (the line after static
/// bindings were resolved). `home` is the resolved home directory (`None` when
/// the location model has none), `probe` analyses a synthetic command line as
/// the hook would and reports the reason when that analysis blocks it.
/// `None` is "nothing observed", never a verdict.
pub fn extract(text: &str, home: Option<&str>, probe: Probe<'_>) -> Option<GitEnvRangeFacts> {
    if text.contains("GIT_")
        || text.contains("source")
        || text.contains(". ")
        || text.contains(".\t")
    {
        let git_on_line = git_may_write_on_line(text);
        if let Some(f) = env_row(text, home, probe, 0, git_on_line) {
            return Some(f);
        }
    }
    if text.contains("config") && text.contains("git") {
        return config_row(text);
    }
    None
}
