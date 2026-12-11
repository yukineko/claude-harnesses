//! Wave 2 B4 — production-destructive commands, gated by the composed profile.
//!
//! When the profile layers (`<HOME>/.config/harness/profile/{baseline,user}.toml` and
//! `scoped_dir(<HOME>/.config/harness/profile/repos, scope)/profile.toml`, composed by
//! `harness_core::profile`) enable `prod_destructive`, a Bash command that runs one of
//! kubectl / helm / terraform / aws / gcloud / psql / mysql / mongosh is DENIED unless it
//! is on that program's enumerated read-only list (anything not listed is treated as
//! mutating: an unknown subcommand is never allowed). When the layers cannot be composed
//! (`Undetermined`: broken TOML, unknown key/category, unreadable file, HOME or scope
//! unresolved) the same programs are denied whatever the subcommand (CLAUDE.md §3), and
//! every other command is left alone. With no profile layer at all nothing changes.
//!
//! The profile is read only AFTER a command line is seen to name one of the eight
//! programs, so every other Bash call does no profile IO.
//!
//! Command-word discovery reuses the detector's argv normalisation
//! (`words::wrapped_command_heads` / `normalized_command`: `sudo`, `env A=1`, `timeout`,
//! path prefixes, ...); `bash -c '<line>'` is re-lexed. Not covered (so not claimed):
//! `$(...)` inside double quotes, variable expansion, `xargs`, side-effecting SQL
//! functions inside an otherwise read-only `SELECT`.

use std::path::Path;

use harness_core::profile::{Category, LayerRead, Profile};
use harness_core::verdict::Determination;

use super::words::{normalized_command, wrapped_command_heads};
use crate::rule_id::PROD_DESTRUCTIVE_REASON;

const CLIS: [&str; 8] = [
    "kubectl",
    "helm",
    "terraform",
    "aws",
    "gcloud",
    "psql",
    "mysql",
    "mongosh",
];
const MAX_DEPTH: usize = 4;

struct Hit {
    cli: &'static str,
    args: Vec<String>,
}

/// The deny reason, or `None` to leave the line to the other rules.
pub(super) fn deny(command: &str, cwd: &Path) -> Option<String> {
    let mut hits = Vec::new();
    collect(command, 0, &mut hits);
    if hits.is_empty() {
        return None;
    }
    match load_profile(cwd) {
        Determination::Known(p) => {
            if !p.denies().contains(&Category::ProdDestructive) {
                return None;
            }
            hits.iter().find(|h| !is_read(h)).map(|h| {
                format!(
                    "{PROD_DESTRUCTIVE_REASON}: `{} {}` is not on the read-only list while the \
                     profile enables prod_destructive",
                    h.cli,
                    h.args.first().map(String::as_str).unwrap_or("")
                )
            })
        }
        Determination::Undetermined(why) => Some(format!(
            "{PROD_DESTRUCTIVE_REASON}: `{}` while the profile layers cannot be determined \
             ({}); refusing rather than guessing",
            hits[0].cli,
            why.as_str()
        )),
    }
}

fn load_profile(cwd: &Path) -> Determination<Profile> {
    let home = harness_core::config::home();
    if home.as_os_str().is_empty() || home == Path::new(harness_core::config::UNDETERMINED_HOME) {
        return Determination::undetermined("prod_destructive: HOME is not determined");
    }
    let dir = home.join(".config/harness/profile");
    let baseline = harness_core::profile::load_layer(&dir.join("baseline.toml"));
    let user = harness_core::profile::load_layer(&dir.join("user.toml"));
    // Outside any git work tree no repo layer can apply: Absent. Inside one, a scope
    // that cannot be resolved is Undetermined (never an empty layer).
    let in_repo = cwd.ancestors().any(|a| a.join(".git").exists());
    let repo = match harness_core::scope::resolve(cwd) {
        Determination::Undetermined(_) if !in_repo => LayerRead::Absent,
        Determination::Known(scope) => {
            let d = harness_core::scope::scoped_dir(&dir.join("repos"), &scope);
            harness_core::profile::load_layer(&d.join("profile.toml"))
        }
        Determination::Undetermined(why) => LayerRead::Undetermined(why),
    };
    harness_core::profile::compose(&baseline, &user, &repo)
}

// ---------------------------------------------------------------- lexing

const LEADING_RESERVED: [&str; 11] = [
    "{", "}", "!", "then", "do", "else", "elif", "if", "while", "until", "time",
];

/// Quote-aware split into pipeline stages / list segments. Operators outside quotes
/// (`; & | newline ( ) backtick`) end a stage; quotes are removed from the words.
fn lex(line: &str) -> Vec<Vec<String>> {
    let mut stages: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '"' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some(&n) if matches!(n, '"' | '\\' | '$' | '`') => {
                                cur.push(n);
                                chars.next();
                            }
                            _ => cur.push('\\'),
                        },
                        _ => cur.push(q),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    if n != '\n' {
                        cur.push(n);
                    }
                }
            }
            ';' | '&' | '|' | '\n' | '(' | ')' | '`' => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
                if !words.is_empty() {
                    stages.push(std::mem::take(&mut words));
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    if !words.is_empty() {
        stages.push(words);
    }
    stages
}

fn collect(line: &str, depth: usize, out: &mut Vec<Hit>) {
    for stage in lex(line) {
        let skip = stage
            .iter()
            .take_while(|w| LEADING_RESERVED.contains(&w.as_str()))
            .count();
        let tokens: Vec<&str> = stage[skip..].iter().map(String::as_str).collect();
        for h in wrapped_command_heads(&tokens) {
            let name = normalized_command(tokens[h]);
            if let Some(cli) = CLIS.iter().find(|c| **c == name) {
                out.push(Hit {
                    cli,
                    args: tokens[h + 1..].iter().map(|s| (*s).to_string()).collect(),
                });
            } else if depth < MAX_DEPTH
                && matches!(name.as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh")
            {
                let rest = &tokens[h + 1..];
                let flag = rest
                    .iter()
                    .position(|t| t.starts_with('-') && !t.starts_with("--") && t.ends_with('c'));
                if let Some(script) = flag.and_then(|i| rest.get(i + 1)) {
                    collect(script, depth + 1, out);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- read-only lists

/// Non-flag words of `args`; the value after a flag in `value_flags` is skipped.
fn positional<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            out.extend(args[i + 1..].iter().map(String::as_str));
            break;
        }
        if a.starts_with('-') && a.len() > 1 {
            if value_flags.contains(&a) {
                i += 1;
            }
        } else {
            out.push(a);
        }
        i += 1;
    }
    out
}

fn is_read(h: &Hit) -> bool {
    match h.cli {
        "kubectl" => kubectl_read(&h.args),
        "helm" => helm_read(&h.args),
        "terraform" => terraform_read(&h.args),
        "aws" => aws_read(&h.args),
        "gcloud" => gcloud_read(&h.args),
        "psql" => sql_client_read(
            &h.args,
            'c',
            "--command",
            &["-l", "--list", "-V", "--version", "-?", "--help"],
        ),
        "mysql" => sql_client_read(
            &h.args,
            'e',
            "--execute",
            &["-V", "--version", "-?", "--help"],
        ),
        "mongosh" => mongosh_read(&h.args),
        _ => false,
    }
}

fn kubectl_read(args: &[String]) -> bool {
    const VF: [&str; 22] = [
        "-n",
        "--namespace",
        "--context",
        "--cluster",
        "--user",
        "--kubeconfig",
        "-s",
        "--server",
        "--token",
        "--as",
        "--as-group",
        "--as-uid",
        "--certificate-authority",
        "--client-certificate",
        "--client-key",
        "--cache-dir",
        "--request-timeout",
        "--tls-server-name",
        "--username",
        "--password",
        "-v",
        "--v",
    ];
    let p = positional(args, &VF);
    match p.first().copied() {
        None => true,
        Some(
            "get" | "describe" | "logs" | "top" | "explain" | "api-resources" | "api-versions"
            | "version" | "cluster-info" | "events" | "diff" | "help" | "completion" | "options",
        ) => true,
        Some("config") => {
            matches!(
                p.get(1).copied(),
                Some("view" | "get-contexts" | "current-context" | "get-clusters" | "get-users")
            )
        }
        Some("auth") => matches!(p.get(1).copied(), Some("can-i" | "whoami")),
        Some("rollout") => matches!(p.get(1).copied(), Some("status" | "history")),
        Some(_) => false,
    }
}

fn helm_read(args: &[String]) -> bool {
    const VF: [&str; 10] = [
        "-n",
        "--namespace",
        "--kube-context",
        "--kubeconfig",
        "--kube-apiserver",
        "--kube-token",
        "--kube-as-user",
        "--kube-as-group",
        "--kube-ca-file",
        "--burst-limit",
    ];
    let p = positional(args, &VF);
    match p.first().copied() {
        None => true,
        Some(
            "list" | "ls" | "status" | "get" | "show" | "template" | "search" | "lint" | "version"
            | "env" | "history" | "verify" | "help" | "completion",
        ) => true,
        Some("repo" | "dependency" | "dep" | "plugin") => matches!(p.get(1).copied(), Some("list")),
        Some(_) => false,
    }
}

fn terraform_read(args: &[String]) -> bool {
    let p = positional(args, &[]);
    match p.first().copied() {
        None => true,
        Some(
            "plan" | "validate" | "show" | "fmt" | "version" | "output" | "providers" | "graph"
            | "help" | "get",
        ) => true,
        Some("workspace") => matches!(p.get(1).copied(), Some("list" | "show")),
        Some("state") => matches!(p.get(1).copied(), Some("list" | "show" | "pull")),
        Some(_) => false,
    }
}

fn aws_read(args: &[String]) -> bool {
    const VF: [&str; 12] = [
        "--profile",
        "--region",
        "--output",
        "--endpoint-url",
        "--query",
        "--ca-bundle",
        "--color",
        "--cli-read-timeout",
        "--cli-connect-timeout",
        "--cli-binary-format",
        "--cli-auto-prompt-file",
        "--debug-file",
    ];
    let p = positional(args, &VF);
    let Some(&svc) = p.first() else { return true };
    if svc == "help" {
        return true;
    }
    let Some(&op) = p.get(1) else { return true };
    match svc {
        "s3" => op == "ls" || op == "help",
        "configure" => matches!(op, "list" | "get" | "list-profiles" | "help"),
        _ => {
            [
                "describe-",
                "list-",
                "get-",
                "head-",
                "lookup-",
                "batch-get-",
            ]
            .iter()
            .any(|pre| op.starts_with(pre))
                || matches!(
                    op,
                    "query" | "scan" | "wait" | "tail" | "filter-log-events" | "help"
                )
        }
    }
}

fn gcloud_read(args: &[String]) -> bool {
    const VF: [&str; 9] = [
        "--project",
        "--format",
        "--account",
        "--zone",
        "--region",
        "--filter",
        "--configuration",
        "--impersonate-service-account",
        "--billing-project",
    ];
    let p = positional(args, &VF);
    if p.is_empty() {
        return true;
    }
    let is_read = |w: &str| {
        matches!(
            w,
            "list" | "describe" | "info" | "version" | "help" | "read" | "get"
        ) || w.starts_with("get-")
            || w.starts_with("list-")
    };
    let is_mut = |w: &str| {
        matches!(
            w,
            "create"
                | "delete"
                | "update"
                | "patch"
                | "start"
                | "stop"
                | "reset"
                | "resize"
                | "ssh"
                | "scp"
                | "deploy"
                | "submit"
                | "run"
                | "import"
                | "export"
                | "enable"
                | "disable"
                | "undelete"
                | "restore"
                | "move"
                | "rename"
                | "cancel"
                | "attach"
                | "detach"
                | "apply"
                | "login"
        ) || [
            "add-", "remove-", "set-", "update-", "create-", "delete-", "enable-", "disable-",
        ]
        .iter()
        .any(|pre| w.starts_with(pre))
    };
    // The verb is the first word that is a known read or mutating verb; resource names
    // come after it. No such word: not on the list.
    for w in &p {
        if is_read(w) {
            return true;
        }
        if is_mut(w) {
            return false;
        }
    }
    false
}

/// `psql -c` / `mysql -e` style clients: read-only iff every statement passed through
/// `flag` is a read-only SQL statement, or a version/help flag is given. No `flag`
/// (interactive session, `-f FILE`, stdin) is not on the list.
fn sql_client_read(args: &[String], flag: char, long: &str, info_flags: &[&str]) -> bool {
    if args.iter().any(|a| info_flags.contains(&a.as_str())) {
        return true;
    }
    let long_eq = format!("{long}=");
    let mut stmts: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "-f" || a == "--file" || a.starts_with("--file=") {
            return false;
        }
        if a == long {
            match args.get(i + 1) {
                Some(v) => stmts.push(v),
                None => return false,
            }
            i += 1;
        } else if let Some(v) = a.strip_prefix(long_eq.as_str()) {
            stmts.push(v);
        } else if a.starts_with('-') && !a.starts_with("--") && a.len() > 1 {
            let body = &a[1..];
            if let Some(pos) = body.find(flag) {
                if !body[..pos].chars().all(|c| c.is_ascii_alphabetic()) {
                    return false;
                } else if pos + 1 < body.len() {
                    stmts.push(&body[pos + 1..]);
                } else if let Some(v) = args.get(i + 1) {
                    stmts.push(v);
                    i += 1;
                } else {
                    return false;
                }
            }
        }
        i += 1;
    }
    !stmts.is_empty() && stmts.iter().all(|s| sql_is_read(s))
}

fn sql_is_read(sql: &str) -> bool {
    const FORBIDDEN: [&str; 30] = [
        "insert", "update", "delete", "drop", "truncate", "alter", "create", "grant", "revoke",
        "into", "merge", "call", "exec", "execute", "copy", "vacuum", "reindex", "lock", "replace",
        "rename", "set", "load", "attach", "do", "refresh", "comment", "cluster", "discard",
        "prepare", "import",
    ];
    if sql.contains("/*") || sql.contains("--") {
        return false;
    }
    let lower = sql.to_lowercase();
    let is_word = |c: char| !(c.is_alphanumeric() || c == '_');
    let mut any = false;
    for stmt in lower.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        any = true;
        if let Some(meta) = stmt.strip_prefix('\\') {
            let ok = !stmt.contains('\n')
                && (meta.starts_with('d')
                    || meta.starts_with('z')
                    || meta == "l"
                    || meta == "l+"
                    || meta == "conninfo");
            if !ok {
                return false;
            }
            continue;
        }
        if stmt.contains('\\') {
            return false;
        }
        let first = stmt.split(is_word).find(|w| !w.is_empty());
        if !matches!(
            first,
            Some("select" | "show" | "explain" | "describe" | "desc")
        ) {
            return false;
        }
        if stmt.split(is_word).any(|w| FORBIDDEN.contains(&w)) {
            return false;
        }
    }
    any
}

fn mongosh_read(args: &[String]) -> bool {
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--version" | "-v" | "--help" | "-h"))
    {
        return true;
    }
    let mut evals: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--eval" {
            match args.get(i + 1) {
                Some(v) => evals.push(v),
                None => return false,
            }
            i += 1;
        } else if let Some(v) = a.strip_prefix("--eval=") {
            evals.push(v);
        } else if a == "--file" || a.starts_with("--file=") {
            return false;
        }
        i += 1;
    }
    !evals.is_empty() && evals.iter().all(|e| mongo_eval_is_read(e))
}

fn mongo_eval_is_read(js: &str) -> bool {
    const METHODS: [&str; 24] = [
        "find",
        "findOne",
        "count",
        "countDocuments",
        "estimatedDocumentCount",
        "aggregate",
        "distinct",
        "getCollectionNames",
        "getCollectionInfos",
        "getName",
        "getSiblingDB",
        "getCollection",
        "limit",
        "skip",
        "sort",
        "toArray",
        "pretty",
        "explain",
        "getIndexes",
        "hello",
        "stats",
        "isMaster",
        "itcount",
        "help",
    ];
    const BARE: [&str; 9] = [
        "ObjectId",
        "ISODate",
        "Date",
        "NumberLong",
        "NumberInt",
        "UUID",
        "print",
        "printjson",
        "Number",
    ];
    if js.contains('=') || js.contains("$out") || js.contains("$merge") {
        return false;
    }
    let t = js.trim();
    let chars: Vec<char> = t.chars().collect();
    let mut calls = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_alphabetic() || chars[i] == '_' || chars[i] == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            if chars.get(i) == Some(&'(') {
                let name: String = chars[start..i].iter().collect();
                let dotted = start > 0 && chars[start - 1] == '.';
                let ok = if dotted {
                    METHODS.contains(&name.as_str())
                } else {
                    BARE.contains(&name.as_str())
                };
                if !ok {
                    return false;
                }
                calls += 1;
            }
        } else {
            i += 1;
        }
    }
    calls > 0 || (t.starts_with("show ") && !t.contains(';'))
}
