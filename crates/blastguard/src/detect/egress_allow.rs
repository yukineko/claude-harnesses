//! Wave 2 B3 — egress allowlist, gated by the composed profile.
//!
//! When a profile layer (read by `profile_layer`, shared with B4/B2) sets
//! `[egress] allow = ["github.com", "*.example.com"]`, a Bash network command whose
//! destination host is outside the allow list is DENIED (rule id `egress`):
//! `curl` / `wget` / `http` / `https` (httpie) / `nc` / `ncat` / `netcat` / `ssh` / `scp` /
//! `rsync`, `git clone|fetch|pull|push|ls-remote` naming an explicit URL, and
//! `git remote add|set-url` with a URL. One bad destination anywhere in a compound command
//! denies the line. A destination whose host cannot be read (`$VAR`, `$(..)`, backticks, no
//! destination at all, IPv6 literal, `curl -K`, `wget -i`, ...) is denied, never guessed.
//!
//! Composition (`harness_core::profile::Profile::egress_allow_layers`): every layer that sets
//! `allow` contributes one list and a host must match ALL lists (intersection: a repo layer
//! can only narrow). A set-but-empty list denies every host. `deny = ["egress"]` in ANY layer
//! denies every network command (named remotes included) and wins over any allow list: the
//! category is "no egress at all", so an `allow` in another layer must not widen it
//! (tighten-only). Without `deny = ["egress"]` and without any allow list nothing changes.
//!
//! Host matching: case-insensitive, trailing dot / port / userinfo stripped (the host of
//! `https://github.com@evil.test/` is `evil.test`). A pattern `*.example.com` matches
//! subdomains only (not the apex, not `evilexample.com`); any other pattern is an exact host.
//!
//! Named remotes (`git push origin`) carry no URL, so they pass an allow list (the remote's
//! URL in git config is not read). Layers that cannot be composed (`Undetermined`) deny only
//! the network commands above. The profile is read only AFTER such a command is seen.
//!
//! Not covered (so not claimed): CLIs outside the list, `xargs`, shell variables,
//! `git -c`-free URL rewrites beyond `url.`/`remote.`/`core.sshcommand`, `git submodule`,
//! `git fetch|pull|push` with a bare `host:path` first argument, the URL a named remote
//! points to, `ssh -o ProxyCommand` beyond the options named in the code, `curl --connect-to`.

use std::path::Path;

use harness_core::profile::Category;
use harness_core::verdict::Determination;

use super::profile_layer::load_profile;
use super::shell_stages::stages;
use super::words::normalized_command;
use crate::rule_id::EGRESS_ALLOWLIST_REASON;

struct Hit {
    cli: String,
    hosts: Vec<String>,
    unknown: Option<String>,
}

/// The deny reason, or `None` to leave the line to the other rules.
pub(super) fn deny(command: &str, cwd: &Path) -> Option<String> {
    let mut hits = Vec::new();
    collect(command, &mut hits);
    if hits.is_empty() {
        return None;
    }
    match load_profile("egress", cwd) {
        Determination::Known(p) => {
            let all = p.denies().contains(&Category::Egress);
            let layers = p.egress_allow_layers();
            if !all && layers.is_empty() {
                return None;
            }
            for h in &hits {
                if all {
                    return Some(format!(
                        "{EGRESS_ALLOWLIST_REASON}: `{}` while the profile denies the egress \
                         category (no network command is allowed)",
                        h.cli
                    ));
                }
                if let Some(why) = &h.unknown {
                    return Some(format!(
                        "{EGRESS_ALLOWLIST_REASON}: `{}` destination cannot be determined \
                         ({why}) while the profile sets an egress allowlist; refusing rather \
                         than guessing",
                        h.cli
                    ));
                }
                for host in &h.hosts {
                    if !layers
                        .iter()
                        .all(|l| l.iter().any(|pat| host_matches(pat, host)))
                    {
                        return Some(format!(
                            "{EGRESS_ALLOWLIST_REASON}: `{}` to host `{host}` which is outside \
                             the profile egress allowlist",
                            h.cli
                        ));
                    }
                }
            }
            None
        }
        Determination::Undetermined(why) => Some(format!(
            "{EGRESS_ALLOWLIST_REASON}: `{}` while the profile layers cannot be determined \
             ({}); refusing rather than guessing",
            hits[0].cli,
            why.as_str()
        )),
    }
}

/// `pat` (`host` or `*.suffix`) against an already-normalised lowercase `host`.
fn host_matches(pat: &str, host: &str) -> bool {
    let pat = pat.trim().trim_end_matches('.').to_ascii_lowercase();
    if pat.is_empty() || host.is_empty() {
        return false;
    }
    match pat.strip_prefix("*.") {
        Some(suffix) => {
            !suffix.is_empty()
                && !suffix.contains('*')
                && host.len() > suffix.len() + 1
                && host.ends_with(suffix)
                && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
        }
        None => !pat.contains('*') && pat == host,
    }
}

fn collect(line: &str, out: &mut Vec<Hit>) {
    for st in stages(line) {
        for &h in &st.heads {
            let name = normalized_command(&st.tokens[h]);
            let args = &st.tokens[h + 1..];
            if let Some(hit) = analyse(&name, args) {
                out.push(hit);
            }
        }
    }
}

fn analyse(name: &str, args: &[String]) -> Option<Hit> {
    let mut hit = Hit {
        cli: name.to_string(),
        hosts: Vec::new(),
        unknown: None,
    };
    match name {
        "curl" => http(&mut hit, args, CURL),
        "wget" => http(&mut hit, args, WGET),
        "http" | "https" => httpie(&mut hit, args),
        "nc" | "ncat" | "netcat" => nc(&mut hit, args),
        "ssh" => ssh(&mut hit, args),
        "scp" => remote_paths(&mut hit, args, "PiFloJcSDX", "J"),
        "rsync" => remote_paths(&mut hit, args, "efTMB@", ""),
        "git" => return git(hit, args),
        _ => return None,
    }
    Some(hit)
}

// ---------------------------------------------------------------- argv splitting

#[derive(Default)]
struct Split {
    pos: Vec<String>,
    dests: Vec<String>,
    vals: Vec<String>,
    flags: Vec<String>,
}

/// Split argv into positionals, destination-option values, other option values and flags.
/// `sv`/`lv`: short chars / long names taking a value; `dsv`/`dlv`: those whose value is a
/// destination. Unknown options are assumed to take no value.
fn split(args: &[String], sv: &str, lv: &[&str], dsv: &str, dlv: &[&str]) -> Split {
    let mut s = Split::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if a == "--" {
            s.pos.extend(args[i..].iter().cloned());
            break;
        }
        if let Some(long) = a.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            s.flags.push(format!("--{name}"));
            let is_dest = dlv.contains(&name);
            if is_dest || lv.contains(&name) {
                let v = inline.or_else(|| take(args, &mut i));
                push_val(&mut s, v, is_dest);
            }
        } else if a.starts_with('-') && a.len() > 1 {
            let cl: Vec<char> = a[1..].chars().collect();
            for (k, c) in cl.iter().enumerate() {
                s.flags.push(format!("-{c}"));
                let is_dest = dsv.contains(*c);
                if is_dest || sv.contains(*c) {
                    let rest: String = cl[k + 1..].iter().collect();
                    let v = if rest.is_empty() {
                        take(args, &mut i)
                    } else {
                        Some(rest)
                    };
                    push_val(&mut s, v, is_dest);
                    break;
                }
            }
        } else {
            s.pos.push(a.clone());
        }
    }
    s
}

fn take(args: &[String], i: &mut usize) -> Option<String> {
    let v = args.get(*i).cloned();
    if v.is_some() {
        *i += 1;
    }
    v
}

fn push_val(s: &mut Split, v: Option<String>, is_dest: bool) {
    if let Some(v) = v {
        if is_dest {
            s.dests.push(v);
        } else {
            s.vals.push(v);
        }
    }
}

// ---------------------------------------------------------------- host parsing

/// Host of a URL / `[user@]host[:port][/path]` word. `Ok(None)` = local (`file://`).
fn url_host(tok: &str) -> Result<Option<String>, String> {
    if tok.contains(['$', '`']) {
        return Err(format!("`{tok}` is expanded by the shell"));
    }
    let rest = match tok.find("://") {
        Some(i)
            if i > 0
                && tok[..i]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            if tok[..i].eq_ignore_ascii_case("file") {
                return Ok(None);
            }
            &tok[i + 3..]
        }
        _ => tok,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = &rest[..end];
    if auth.contains(['\\', '%']) {
        return Err(format!("`{tok}` has an escaped authority"));
    }
    host_port(auth.rsplit('@').next().unwrap_or(auth), tok)
}

fn host_port(hp: &str, tok: &str) -> Result<Option<String>, String> {
    if hp.starts_with('[') {
        return Err(format!("`{tok}` is an IPv6 literal"));
    }
    let host = match hp.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h,
        Some(_) => return Err(format!("`{tok}` has a malformed port")),
        None => hp,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!("`{tok}` has no readable host"));
    }
    Ok(Some(host))
}

/// `[user@]host:path` / `host::module` (no `/` before the first `:`).
fn scp_host(tok: &str) -> Result<Option<String>, String> {
    if tok.contains(['$', '`']) {
        return Err(format!("`{tok}` is expanded by the shell"));
    }
    if tok.contains("://") {
        return url_host(tok);
    }
    let Some(colon) = tok.find(':') else {
        return Ok(None);
    };
    if tok[..colon].contains('/') {
        return Ok(None);
    }
    let h = &tok[..colon];
    host_port(h.rsplit('@').next().unwrap_or(h), tok)
}

fn add(hit: &mut Hit, r: Result<Option<String>, String>) {
    match r {
        Ok(Some(h)) => hit.hosts.push(h),
        Ok(None) => {}
        Err(e) => {
            hit.unknown.get_or_insert(e);
        }
    }
}

fn no_destination(hit: &mut Hit) {
    hit.unknown
        .get_or_insert_with(|| "no destination host is named".to_string());
}

// ---------------------------------------------------------------- per-CLI

struct HttpOpts {
    sv: &'static str,
    lv: &'static [&'static str],
    dsv: &'static str,
    dlv: &'static [&'static str],
    unknown_flags: &'static [&'static str],
    info: &'static [&'static str],
}

const CURL: HttpOpts = HttpOpts {
    sv: "AbcCdDeEFHmoPQrtTuUwXyYz",
    lv: &[
        "header",
        "data",
        "data-raw",
        "data-binary",
        "data-urlencode",
        "data-ascii",
        "form",
        "form-string",
        "output",
        "user",
        "user-agent",
        "request",
        "cookie",
        "cookie-jar",
        "referer",
        "upload-file",
        "write-out",
        "max-time",
        "connect-timeout",
        "retry",
        "retry-delay",
        "retry-max-time",
        "range",
        "proxy-user",
        "dump-header",
        "json",
        "cert",
        "key",
        "cacert",
        "capath",
        "limit-rate",
        "interface",
        "resolve",
        "output-dir",
        "time-cond",
        "continue-at",
        "url-query",
        "proto",
        "proto-redir",
        "max-redirs",
        "max-filesize",
        "speed-limit",
        "speed-time",
        "stderr",
        "noproxy",
        "oauth2-bearer",
    ],
    dsv: "x",
    dlv: &[
        "url",
        "proxy",
        "preproxy",
        "doh-url",
        "socks5",
        "socks5-hostname",
        "socks4",
        "socks4a",
    ],
    unknown_flags: &["-K", "--config", "--connect-to"],
    info: &["-V", "--version", "-h", "--help"],
};

const WGET: HttpOpts = HttpOpts {
    sv: "OoaPeiBtTwQUARDIXl",
    lv: &[
        "output-document",
        "output-file",
        "append-output",
        "directory-prefix",
        "execute",
        "input-file",
        "base",
        "tries",
        "timeout",
        "dns-timeout",
        "connect-timeout",
        "read-timeout",
        "wait",
        "waitretry",
        "quota",
        "user-agent",
        "header",
        "referer",
        "user",
        "password",
        "http-user",
        "http-password",
        "post-data",
        "post-file",
        "body-data",
        "body-file",
        "method",
        "limit-rate",
        "accept",
        "reject",
        "domains",
        "exclude-domains",
        "include-directories",
        "exclude-directories",
        "level",
        "load-cookies",
        "save-cookies",
        "certificate",
        "private-key",
        "ca-certificate",
        "bind-address",
    ],
    dsv: "",
    dlv: &[],
    unknown_flags: &["-i", "--input-file", "-B", "--base"],
    info: &["-V", "--version", "-h", "--help"],
};

fn http(hit: &mut Hit, args: &[String], o: HttpOpts) {
    let s = split(args, o.sv, o.lv, o.dsv, o.dlv);
    if let Some(f) = s
        .flags
        .iter()
        .find(|f| o.unknown_flags.contains(&f.as_str()))
    {
        hit.unknown
            .get_or_insert(format!("`{f}` reads its targets from elsewhere"));
    }
    for d in s.dests.iter().chain(s.pos.iter()) {
        add(hit, url_host(d));
    }
    if s.dests.is_empty()
        && s.pos.is_empty()
        && !s.flags.iter().any(|f| o.info.contains(&f.as_str()))
    {
        no_destination(hit);
    }
}

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS"];

fn httpie(hit: &mut Hit, args: &[String]) {
    let s = split(
        args,
        "aAops",
        &[
            "auth",
            "auth-type",
            "output",
            "print",
            "style",
            "timeout",
            "cert",
            "cert-key",
            "verify",
            "ssl",
            "max-redirects",
            "pretty",
            "default-scheme",
            "session",
            "session-read-only",
            "max-headers",
            "response-charset",
            "response-mime",
            "format-options",
        ],
        "",
        &["proxy"],
    );
    for d in &s.dests {
        add(hit, url_host(d));
    }
    let mut pos = s.pos.iter();
    let first = pos.next().map(String::as_str);
    let url = match first {
        Some(m) if METHODS.contains(&m) => pos.next().map(String::as_str),
        other => other,
    };
    match url {
        Some(u) => {
            let u = u.strip_prefix(':').filter(|r| !r.is_empty()).map_or_else(
                || u.to_string(),
                |r| format!("localhost:{}", r.split('/').next().unwrap_or("")),
            );
            add(hit, url_host(&u));
        }
        None => {
            if !s
                .flags
                .iter()
                .any(|f| ["--version", "--help", "-h"].contains(&f.as_str()))
            {
                no_destination(hit);
            }
        }
    }
}

fn nc(hit: &mut Hit, args: &[String]) {
    let s = split(args, "psiIOTxXPqwWZ", &[], "", &[]);
    for p in &s.pos {
        if !p.chars().all(|c| c.is_ascii_digit()) {
            add(hit, url_host(p));
        }
    }
}

fn ssh(hit: &mut Hit, args: &[String]) {
    let s = split(args, "bcEeFIiLlmOopQRSWw", &[], "J", &[]);
    for d in &s.dests {
        for j in d.split(',') {
            add(hit, url_host(j));
        }
    }
    for v in &s.vals {
        let l = v.to_ascii_lowercase();
        if l.starts_with("proxycommand") || l.starts_with("proxyjump") {
            hit.unknown
                .get_or_insert("an ssh proxy option reroutes the connection".to_string());
        }
    }
    match s.pos.first() {
        Some(h) => add(hit, url_host(h)),
        None => {
            if !s.flags.iter().any(|f| f == "-V") {
                no_destination(hit);
            }
        }
    }
}

/// `scp` / `rsync`: every positional that is `[user@]host:path` / `rsync://` names a host;
/// plain paths are local and name none.
fn remote_paths(hit: &mut Hit, args: &[String], sv: &str, dsv: &str) {
    let s = split(args, sv, &[], dsv, &[]);
    for d in &s.dests {
        for j in d.split(',') {
            add(hit, url_host(j));
        }
    }
    for p in &s.pos {
        add(hit, scp_host(p));
    }
}

// ---------------------------------------------------------------- git

const GIT_GLOBAL_VALUE: [&str; 6] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
];

fn git(mut hit: Hit, args: &[String]) -> Option<Hit> {
    let mut i = 0;
    let mut sub = None;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if GIT_GLOBAL_VALUE.contains(&a) {
            if let Some(v) = args.get(i) {
                if a == "-c" {
                    let l = v.to_ascii_lowercase();
                    if [
                        "url.",
                        "remote.",
                        "core.sshcommand",
                        "core.gitproxy",
                        "http.proxy",
                    ]
                    .iter()
                    .any(|p| l.starts_with(p))
                    {
                        hit.unknown
                            .get_or_insert(format!("`git -c {v}` can reroute the remote"));
                    }
                }
                i += 1;
            }
        } else if a.starts_with('-') {
            continue;
        } else {
            sub = Some(a);
            break;
        }
    }
    let rest = &args[i..];
    let sub = sub?;
    hit.cli = format!("git {sub}");
    match sub {
        "clone" => {
            let s = split(
                rest,
                "boucj",
                &[
                    "branch",
                    "depth",
                    "origin",
                    "reference",
                    "reference-if-able",
                    "template",
                    "config",
                    "jobs",
                    "separate-git-dir",
                    "upload-pack",
                    "filter",
                    "server-option",
                    "shallow-since",
                    "shallow-exclude",
                    "bundle-uri",
                ],
                "",
                &[],
            );
            git_positionals(&mut hit, &s, true);
        }
        "ls-remote" => {
            let s = split(
                rest,
                "o",
                &["upload-pack", "exec", "server-option", "sort"],
                "",
                &[],
            );
            git_positionals(&mut hit, &s, true);
        }
        "fetch" | "pull" | "push" => {
            let s = split(
                rest,
                "josX",
                &[
                    "depth",
                    "jobs",
                    "upload-pack",
                    "receive-pack",
                    "exec",
                    "push-option",
                    "strategy",
                    "strategy-option",
                    "shallow-since",
                    "shallow-exclude",
                    "deepen",
                    "negotiation-tip",
                ],
                "",
                &["repo"],
            );
            git_positionals(&mut hit, &s, false);
        }
        "remote" => {
            let s = split(rest, "tm", &["track", "master"], "", &[]);
            let action = s.pos.first().map(String::as_str);
            if !matches!(action, Some("add" | "set-url")) {
                return None;
            }
            for p in s.pos.iter().skip(2) {
                add(&mut hit, git_url(p, true));
            }
        }
        _ => return None,
    }
    Some(hit)
}

/// `first_is_repo`: the first positional is the repository (clone / ls-remote), so a bare
/// `host:path` there counts. Elsewhere only a scheme or `user@host:` form is read as a URL.
fn git_positionals(hit: &mut Hit, s: &Split, first_is_repo: bool) {
    for d in &s.dests {
        add(hit, git_url(d, true));
    }
    if first_is_repo && s.pos.is_empty() && s.dests.is_empty() {
        no_destination(hit);
    }
    for (n, p) in s.pos.iter().enumerate() {
        add(hit, git_url(p, first_is_repo && n == 0));
    }
}

/// A git positional: URL, scp-like `user@host:path`, or (when `bare`) `host:path`. Anything
/// else (named remote, refspec, path) names no host.
fn git_url(p: &str, bare: bool) -> Result<Option<String>, String> {
    if p.contains(['$', '`']) {
        return Err(format!("`{p}` is expanded by the shell"));
    }
    let scheme = p.find("://").is_some_and(|i| {
        i > 0
            && p[..i]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if scheme {
        return url_host(p);
    }
    let Some(colon) = p.find(':') else {
        return Ok(None);
    };
    if p[..colon].contains('/') || !(bare || p[..colon].contains('@')) {
        return Ok(None);
    }
    scp_host(p)
}
