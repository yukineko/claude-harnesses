//! Wave 2 B2 — secret paths and secret exfiltration, gated by the composed profile.
//!
//! When the profile layers (read by `profile_layer`, shared with B4) enable `secrets`:
//!   * `Read` / `Grep` / `Glob` naming a secret path are DENIED (`secrets-read`);
//!   * a Bash command that reads a secret path with a reader program (`cat`, `grep`, `cp`,
//!     `base64`, ... or a `<` redirect) is DENIED (`secrets-read`);
//!   * a network program (`curl`, `wget`, `scp`, `rsync`, `nc`, ...) handed a secret path,
//!     a secret-named environment variable (`$GITHUB_TOKEN`, `${API_KEY}`, ...) or fed by an
//!     environment dump (`env | curl`, `printenv | nc`) is DENIED (`secrets-exfil`).
//!
//! When the layers cannot be composed (`Undetermined`) ONLY a call that matched a secret
//! path / secret exfiltration shape is denied (CLAUDE.md §3); everything else is left
//! alone. With no profile layer at all nothing changes. The profile is read only AFTER a
//! secret match, so unrelated calls do no profile IO.
//!
//! Secret paths: `~/.ssh` (except `*.pub`), `.env` / `.env.*` (not `.example` / `.sample` /
//! `.template`), `~/.aws/{credentials,config}`, `~/.config/gcloud`, `~/.kube/config`,
//! `~/.netrc`, `~/.pgpass`, `~/.docker/config.json`, `*.pem`, `*.key`, `id_rsa*`,
//! `id_ed25519*` (not `.pub`). The enclosing dir of a home secret (`~/.aws`, `~/.kube`,
//! `~/.docker`) counts so `grep -r` / `rsync -a` over it is caught.
//!
//! A `Grep` whose root is `$HOME` (or an ancestor of it) is DENIED (it reaches every home
//! secret). `ssh` (`-i <key>`), `dig` / `nslookup` / `host` / `drill` are network programs
//! here: a secret path or secret-named variable in their words is DENIED. An environment
//! dump counts only when a pipe (also through `( )` / `{ }` groups) or a `<( )` substitution or unbalanced grouping links it to a network program (`env; curl` is two independent
//! commands and is not denied).
//!
//! Not covered (so not claimed): a `Glob` rooted at `$HOME`, a parent of a secret that is
//! not itself listed, readers not in the list below, ICMP channels, variable-indirect
//! paths.

use std::path::{Component, Path, PathBuf};

use harness_core::profile::Category;
use harness_core::verdict::Determination;

use super::profile_layer::load_profile;
use super::shell_stages::{stages, Stage};
use super::words::normalized_command;
use crate::rule_id::{SECRETS_EXFIL_REASON, SECRETS_READ_REASON};

const READERS: [&str; 45] = [
    "cat", "tac", "less", "more", "head", "tail", "grep", "egrep", "fgrep", "zgrep", "rg", "ag",
    "ack", "cp", "mv", "base64", "xxd", "od", "hexdump", "strings", "sed", "awk", "cut", "sort",
    "uniq", "nl", "bat", "batcat", "view", "vi", "vim", "nano", "openssl", "diff", "sdiff",
    "diff3", "cmp", "paste", "join", "comm", "column", "fold", "fmt", "rev", "dd",
];
/// Readers whose first positional operand is a pattern / script, not a file.
const PATTERN_FIRST: [&str; 9] = [
    "grep", "egrep", "fgrep", "zgrep", "rg", "ag", "ack", "sed", "awk",
];
const NETWORK: [&str; 19] = [
    "curl", "wget", "http", "https", "xh", "nc", "ncat", "netcat", "socat", "telnet", "ftp",
    "sftp", "scp", "rsync", "ssh", "dig", "nslookup", "host", "drill",
];
const MAX_DEPTH: usize = 3;

// ---------------------------------------------------------------- path rules

fn lexical(p: PathBuf) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve(word: &str, cwd: &Path, home: &Path) -> PathBuf {
    let expanded = if word == "~" || word == "$HOME" || word == "${HOME}" {
        home.to_path_buf()
    } else if let Some(r) = word
        .strip_prefix("~/")
        .or_else(|| word.strip_prefix("$HOME/"))
        .or_else(|| word.strip_prefix("${HOME}/"))
    {
        home.join(r)
    } else {
        PathBuf::from(word)
    };
    lexical(if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    })
}

fn name_is_secret(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if n.ends_with(".pub") {
        return false;
    }
    if n == ".env" {
        return true;
    }
    if n.starts_with(".env.") {
        return !(n.ends_with(".example") || n.ends_with(".sample") || n.ends_with(".template"));
    }
    n.ends_with(".pem")
        || n.ends_with(".key")
        || ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
            .iter()
            .any(|p| n.starts_with(p))
}

/// Glob text (`.env*`, `**/*.pem`, `id_rsa*`): is its basename a secret name?
fn glob_name_is_secret(pat: &str) -> bool {
    let base = pat.rsplit('/').next().unwrap_or(pat).to_ascii_lowercase();
    if base.ends_with(".pub") {
        return false;
    }
    if base.starts_with(".env") {
        return !(base.ends_with(".example")
            || base.ends_with(".sample")
            || base.ends_with(".template"));
    }
    base.ends_with(".pem")
        || base.ends_with(".key")
        || ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
            .iter()
            .any(|p| base.starts_with(p))
}

fn home_rel_is_secret(rel: &[String]) -> bool {
    let c = |i: usize| rel.get(i).map(String::as_str);
    match c(0) {
        Some(".ssh") => rel.len() == 1 || !rel.last().is_some_and(|l| l.ends_with(".pub")),
        Some(".aws") => {
            rel.len() == 1 || (rel.len() == 2 && matches!(c(1), Some("credentials" | "config")))
        }
        Some(".kube") => rel.len() == 1 || (rel.len() == 2 && c(1) == Some("config")),
        Some(".docker") => rel.len() == 1 || (rel.len() == 2 && c(1) == Some("config.json")),
        Some(".netrc" | ".pgpass") => rel.len() == 1,
        Some(".config") => c(1) == Some("gcloud"),
        _ => false,
    }
}

fn is_secret_path(path: &Path, home: &Path) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(name_is_secret)
    {
        return true;
    }
    let comps: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if let Ok(rel) = path.strip_prefix(home) {
        let rel: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        return home_rel_is_secret(&rel);
    }
    if home == Path::new(harness_core::config::UNDETERMINED_HOME) || home.as_os_str().is_empty() {
        // HOME unknown: the home-relative shapes may sit under any prefix (§3).
        return (0..comps.len()).any(|i| home_rel_is_secret(&comps[i..]));
    }
    false
}

fn word_is_secret(word: &str, cwd: &Path, home: &Path) -> bool {
    let w = word.trim_start_matches('<');
    if w.is_empty() {
        return false;
    }
    let mut cands = vec![w];
    if let Some((_, v)) = w.split_once('=') {
        cands.push(v);
    }
    cands.iter().any(|c| {
        let c = c
            .trim_start_matches('@')
            .trim_start_matches('<')
            .trim_end_matches([')', ';']);
        !c.is_empty() && is_secret_path(&resolve(c, cwd, home), home)
    })
}

// ---------------------------------------------------------------- gating

fn gate(prefix: &str, detail: String, cwd: &Path) -> Option<String> {
    match load_profile("secrets", cwd) {
        Determination::Known(p) => p
            .denies()
            .contains(&Category::Secrets)
            .then(|| format!("{prefix}: {detail} while the profile enables secrets")),
        Determination::Undetermined(why) => Some(format!(
            "{prefix}: {detail} while the profile layers cannot be determined ({}); refusing \
             rather than guessing",
            why.as_str()
        )),
    }
}

// ---------------------------------------------------------------- Read / Grep / Glob

/// Deny reason for a `Read` / `Grep` / `Glob` call that names a secret path.
pub(super) fn deny_tool(tool: &str, input: &serde_json::Value, cwd: &Path) -> Option<String> {
    let s = |k: &str| {
        input
            .get(k)
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
    };
    let home = harness_core::config::home();
    let base = |p: Option<&str>| p.map_or_else(|| cwd.to_path_buf(), |p| resolve(p, cwd, &home));
    let hit: Option<String> = match tool {
        "Read" => s("file_path")
            .filter(|p| is_secret_path(&resolve(p, cwd, &home), &home))
            .map(str::to_string),
        "Grep" => {
            let path = s("path");
            path.filter(|p| {
                let r = resolve(p, cwd, &home);
                is_secret_path(&r, &home) || grep_root_covers_home(&r, &home)
            })
            .map(str::to_string)
            .or_else(|| {
                // No explicit path: the search root is the cwd; rooted at `$HOME` itself.
                (path.is_none() && cwd == home).then(|| cwd.display().to_string())
            })
            .or_else(|| {
                s("glob")
                    .filter(|g| glob_hits(g, &base(path), &home))
                    .map(str::to_string)
            })
        }
        "Glob" => {
            let path = s("path");
            path.filter(|p| is_secret_path(&resolve(p, cwd, &home), &home))
                .map(str::to_string)
                .or_else(|| {
                    s("pattern")
                        .filter(|g| glob_hits(g, &base(path), &home))
                        .map(str::to_string)
                })
        }
        _ => None,
    };
    let hit = hit?;
    gate(SECRETS_READ_REASON, format!("`{tool}` of `{hit}`"), cwd)
}

/// A recursive Grep rooted at `$HOME` (or an ancestor of it) reaches every home secret.
/// An undetermined / empty HOME cannot be compared, so it is not claimed (see module doc).
fn grep_root_covers_home(root: &Path, home: &Path) -> bool {
    if home == Path::new(harness_core::config::UNDETERMINED_HOME) || home.as_os_str().is_empty() {
        return false;
    }
    home.starts_with(root)
}

/// A glob names a secret when its basename does, or its literal directory prefix is one.
fn glob_hits(pat: &str, base: &Path, home: &Path) -> bool {
    if glob_name_is_secret(pat) {
        return true;
    }
    let prefix: Vec<&str> = pat
        .split('/')
        .take_while(|c| !c.contains(['*', '?', '[', '{']))
        .collect();
    let lit = prefix.join("/");
    !lit.is_empty() && is_secret_path(&resolve(&lit, base, home), home)
}

// ---------------------------------------------------------------- Bash

fn secret_env_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "PASSPHRASE",
        "CREDENTIAL",
        "BEARER",
        "APIKEY",
        "API_KEY",
        "PRIVATE_KEY",
        "ACCESS_KEY",
    ]
    .iter()
    .any(|k| n.contains(k))
        || n.ends_with("_KEY")
        || n == "KEY"
}

/// The first secret-named variable referenced as `$NAME` / `${NAME...}` in `word`.
fn secret_env_ref(word: &str) -> Option<String> {
    let b: Vec<char> = word.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '$' {
            let mut j = i + 1;
            if b.get(j) == Some(&'{') {
                j += 1;
            }
            let start = j;
            while j < b.len() && (b[j].is_alphanumeric() || b[j] == '_') {
                j += 1;
            }
            let name: String = b[start..j].iter().collect();
            if !name.is_empty() && secret_env_name(&name) {
                return Some(name);
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    None
}

/// Quote-aware `(` / `)` / `{` / `}` balance; `false` when the grouping is not closed.
fn balanced(line: &str) -> bool {
    let (mut paren, mut quote) = (0i32, None::<char>);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => {
                chars.next();
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => paren += 1,
            (None, ')') => paren -= 1,
            _ => {}
        }
        if paren < 0 {
            return false;
        }
    }
    paren == 0 && quote.is_none()
}

/// Words that are not redirections: `2>&1`, `>&2`, `0</dev/null`, `&>f` are dropped, and a
/// bare `>` / `2>` / `<` also drops its target word (`env > f`, `env 2> /dev/null`).
fn non_redirect_words(words: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut skip_target = false;
    for w in words {
        if std::mem::take(&mut skip_target) {
            continue;
        }
        let body = w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if body.starts_with(['<', '>']) {
            let target = body.trim_start_matches(['<', '>', '&', '|']);
            skip_target = target.is_empty();
        } else {
            out.push(w.as_str());
        }
    }
    out
}

fn is_env_dump(st: &Stage) -> bool {
    let name = st
        .tokens
        .first()
        .map(|t| normalized_command(t))
        .unwrap_or_default();
    let rest = non_redirect_words(&st.tokens[st.tokens.len().min(1)..]);
    match name.as_str() {
        "env" | "set" => rest.is_empty(),
        "printenv" => rest.is_empty() || rest.iter().any(|a| secret_env_name(a)),
        "export" | "declare" | "typeset" => rest.first().is_some_and(|a| *a == "-p"),
        _ => false,
    }
}

/// Deny reason for a Bash line that reads a secret path or ships a secret out.
pub(super) fn deny_bash(command: &str, cwd: &Path) -> Option<String> {
    let home = harness_core::config::home();
    let (prefix, detail) = scan(command, cwd, &home, 0)?;
    gate(prefix, detail, cwd)
}

fn scan(command: &str, cwd: &Path, home: &Path, depth: usize) -> Option<(&'static str, String)> {
    let sts = stages(command);
    let mut dump = false;
    // A pipe seen after some dump: a later network stage may be fed by it.
    let mut armed = false;
    let mut net: Option<String> = None;
    let mut net_any: Option<String> = None;
    for st in &sts {
        // An environment dump reaches a network program through a pipe after it
        // (`env | ... | curl`, `(env) | curl`, `{ env; } | curl`); `env; curl` and
        // `(env); curl` run independently. Order is tracked per stage, not per group.
        if dump && st.piped {
            armed = true;
        }
        dump |= is_env_dump(st);
        // `< path` / `<path` redirect: a read whatever the program is.
        for (i, w) in st.tokens.iter().enumerate() {
            let target = if w == "<" {
                st.tokens.get(i + 1).map(String::as_str)
            } else {
                w.strip_prefix('<')
            };
            if target.is_some_and(|t| word_is_secret(t, cwd, home)) {
                return Some((
                    SECRETS_READ_REASON,
                    format!("`<` redirect from `{}`", target.unwrap_or("")),
                ));
            }
        }
        for &h in &st.heads {
            let name = normalized_command(&st.tokens[h]);
            let args = &st.tokens[h + 1..];
            if READERS.contains(&name.as_str()) {
                let has_pat_flag = args
                    .iter()
                    .any(|a| a == "-e" || a.starts_with("--regexp") || a == "-f");
                let skip = usize::from(PATTERN_FIRST.contains(&name.as_str()) && !has_pat_flag);
                let mut seen = 0;
                for a in args {
                    if a == "--" || (a.starts_with('-') && !a.contains('=')) {
                        continue;
                    }
                    seen += 1;
                    if seen > skip && word_is_secret(a, cwd, home) {
                        return Some((SECRETS_READ_REASON, format!("`{name} {a}`")));
                    }
                }
            } else if NETWORK.contains(&name.as_str()) {
                for a in args {
                    if word_is_secret(a, cwd, home) {
                        return Some((
                            SECRETS_EXFIL_REASON,
                            format!("`{name}` is given secret path `{a}`"),
                        ));
                    }
                    if let Some(v) = secret_env_ref(a) {
                        return Some((
                            SECRETS_EXFIL_REASON,
                            format!("`{name}` is given secret variable `${v}`"),
                        ));
                    }
                    if depth < MAX_DEPTH && (a.contains("$(") || a.contains('`')) {
                        let inner = a.replace("$(", " ; ").replace(')', " ; ");
                        if let Some(hit) = scan(&inner, cwd, home, depth + 1) {
                            return Some(hit);
                        }
                    }
                }
                net_any.get_or_insert_with(|| name.clone());
                if armed {
                    net.get_or_insert(name);
                }
            }
        }
    }
    if net.is_none() && dump {
        // Structure the stage model cannot follow: a process substitution (`@<(env)`) or
        // unbalanced grouping. Undetermined resolves to the restrictive side (§3).
        if let Some(n) = net_any {
            if command.contains("<(") || command.contains(">(") || !balanced(command) {
                net = Some(n);
            }
        }
    }
    net.map(|n| {
        (
            SECRETS_EXFIL_REASON,
            format!("environment dump piped toward `{n}`"),
        )
    })
}
