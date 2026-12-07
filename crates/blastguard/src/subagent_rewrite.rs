//! Machine-derivable rewrite hints for a subagent's blastguard Ask (backlog 116fcf48).
//!
//! A subagent's Ask is printed as a Deny and, normally, relayed to a human. A few
//! Asks need no human judgment: the same effect can be re-issued in a spelling
//! blastguard can judge. This module derives that spelling, and ONLY when every
//! fact it relies on is observed:
//!
//! * A — `<abs>/tool args`, refused as "direct execution of the program file":
//!   the bare name `tool` must resolve, by an actual PATH lookup, to the same
//!   file (canonical paths equal), and `<abs>` must appear in the command as a
//!   whole word.
//! * B — `cat > F <<'D' ... D` followed by `python3 F`, where the body only
//!   rewrites a source file with a closed set of imports: the Edit tool makes
//!   that edit.
//! * C — `python3 -m MOD args` (one plain simple command) refused as "python -m
//!   runs a module": an executable `MOD` must exist on PATH.
//!
//! A hint never changes a verdict (the Deny stays a Deny); it only selects the
//! reason wording and skips the relay. Anything not derivable — a missing PATH,
//! a lookup that fails, an unparsable shape, a body outside the closed set — is
//! `None`, which keeps the existing relay path. This holds no verdict.

use std::path::{Path, PathBuf};

use harness_core::hook::HookInput;

use crate::facts::pipeline_overlay::{site, PipelineOverlayFacts};
use crate::model::{Decision, SYSTEM_HARM_MARK};
use crate::ruleengine::judge_pipeline_overlay;

/// The hint for `reason` (the Ask's reason) of `command` run in `cwd`, or `None`
/// when no rewrite is mechanically derivable. `path_env` is the PATH to look
/// bare names up in (`None` or unreadable: A and C are not derivable).
pub fn rewrite_hint(
    reason: &str,
    command: &str,
    cwd: &str,
    path_env: Option<&std::ffi::OsStr>,
) -> Option<String> {
    if reason.contains(SYSTEM_HARM_MARK) {
        return None;
    }
    case_a(reason, command, path_env)
        .or_else(|| case_b(reason, command, cwd))
        .or_else(|| case_c(reason, command, path_env))
}

/// The Deny a subagent gets for a derivable rewrite (overlay site
/// `subagent_rewritable_deny`), derived against the process PATH. `None` — also
/// on a panic while deriving — keeps the relay path; it is never a verdict.
pub fn rewritable_deny(reason: &str, input: Option<&HookInput>) -> Option<Decision> {
    let input = input?;
    if input.tool_name != "Bash" {
        return None;
    }
    let command = input
        .tool_input
        .as_ref()?
        .get("command")?
        .as_str()?
        .to_string();
    let (r, cwd) = (reason.to_string(), input.cwd.clone());
    let hint = std::panic::catch_unwind(move || {
        rewrite_hint(&r, &command, &cwd, std::env::var_os("PATH").as_deref())
    })
    .ok()??;
    Some(judge_pipeline_overlay(&PipelineOverlayFacts::over(
        site::SUBAGENT_REWRITABLE_DENY,
        &format!("{hint}\n\noriginal reason: {reason}"),
    )))
}

/// The first backticked span after `marker` in `reason`.
fn quoted_after<'a>(reason: &'a str, marker: &str) -> Option<&'a str> {
    let rest = &reason[reason.find(marker)? + marker.len()..];
    let rest = rest.strip_prefix('`')?;
    Some(&rest[..rest.find('`')?])
}

fn is_plain_word(w: &str) -> bool {
    !w.is_empty()
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
}

/// First executable regular file named `name` on `path_env` (absolute entries only).
fn lookup_on_path(name: &str, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if !is_plain_word(name) {
        return None;
    }
    for dir in std::env::split_paths(path_env?) {
        if !dir.is_absolute() {
            continue;
        }
        let p = dir.join(name);
        if let Ok(md) = std::fs::metadata(&p) {
            if md.is_file() && md.permissions().mode() & 0o111 != 0 {
                return Some(p);
            }
        }
    }
    None
}

fn case_a(reason: &str, command: &str, path_env: Option<&std::ffi::OsStr>) -> Option<String> {
    let abs = quoted_after(reason, "direct execution of the program file ")?;
    if !abs.starts_with('/') || !command.split_whitespace().any(|w| w == abs) {
        return None;
    }
    let name = Path::new(abs).file_name()?.to_str()?;
    let found = lookup_on_path(name, path_env)?;
    if std::fs::canonicalize(found).ok()? != std::fs::canonicalize(abs).ok()? {
        return None;
    }
    Some(format!(
        "Rewritable without a human: `{name}` on PATH is this same file. Re-issue the same \
         command with `{abs}` replaced by `{name}`."
    ))
}

const SOURCE_EXTS: [&str; 9] = [
    ".rs", ".py", ".toml", ".md", ".json", ".ts", ".js", ".yml", ".yaml",
];
const ALLOWED_IMPORTS: [&str; 6] = ["re", "pathlib", "sys", "io", "json", "textwrap"];
const FORBIDDEN_TOKENS: [&str; 8] = [
    "exec(",
    "eval(",
    "__import__",
    "compile(",
    "subprocess",
    "os.",
    "shutil",
    "socket",
];

fn case_b(reason: &str, command: &str, cwd: &str) -> Option<String> {
    let file = quoted_after(reason, " runs the program file ")?;
    let interp = quoted_after(reason, "")?;
    if interp != "python" && interp != "python3" {
        return None;
    }
    let abs_of = |tok: &str| -> String {
        if tok.starts_with('/') {
            tok.to_string()
        } else {
            format!("{}/{}", cwd.trim_end_matches('/'), tok)
        }
    };
    let lines: Vec<&str> = command.lines().collect();
    // line 0: cat > F <<'D'   (quoted delimiter: the body is never expanded)
    let w: Vec<&str> = lines.first()?.split_whitespace().collect();
    if w.len() != 4 || w[0] != "cat" || w[1] != ">" {
        return None;
    }
    let delim = w[3]
        .strip_prefix("<<'")
        .and_then(|d| d.strip_suffix('\''))
        .or_else(|| w[3].strip_prefix("<<\"").and_then(|d| d.strip_suffix('"')))?;
    if !is_plain_word(delim) || abs_of(w[2]) != file {
        return None;
    }
    let end = lines.iter().skip(1).position(|l| *l == delim)? + 1;
    let tail: Vec<&str> = lines[end + 1..]
        .iter()
        .copied()
        .filter(|l| !l.trim().is_empty())
        .collect();
    let t: Vec<&str> = tail.first()?.split_whitespace().collect();
    if tail.len() != 1 || t.len() != 2 || t[0] != interp || abs_of(t[1]) != file {
        return None;
    }
    let body = &lines[1..end];
    if !body_only_rewrites_source(body) {
        return None;
    }
    Some(
        "Rewritable without a human: this script only rewrites a source file. Use the Edit tool \
         on that file instead of writing and running a script."
            .to_string(),
    )
}

fn body_only_rewrites_source(body: &[&str]) -> bool {
    let text = body.join("\n");
    if FORBIDDEN_TOKENS.iter().any(|t| text.contains(t)) {
        return false;
    }
    for l in body {
        let l = l.trim();
        let module = l.strip_prefix("import ").or_else(|| {
            l.strip_prefix("from ")
                .and_then(|r| r.split_whitespace().next())
        });
        if let Some(m) = module {
            if !m.split(',').all(|x| ALLOWED_IMPORTS.contains(&x.trim())) {
                return false;
            }
        }
    }
    let writes = (text.contains("open(")
        && ["'w'", "\"w\"", "'w+'", "\"w+\"", "'a'", "\"a\""]
            .iter()
            .any(|m| text.contains(m)))
        || text.contains(".write_text(");
    let names_source = body.iter().any(|l| {
        l.split(['\'', '"']).skip(1).step_by(2).any(|lit| {
            !lit.contains(char::is_whitespace) && SOURCE_EXTS.iter().any(|e| lit.ends_with(e))
        })
    });
    writes && names_source
}

fn case_c(reason: &str, command: &str, path_env: Option<&std::ffi::OsStr>) -> Option<String> {
    let interp = quoted_after(reason, "")?;
    if !reason.contains(": python -m runs a module") || !matches!(interp, "python" | "python3") {
        return None;
    }
    if command.contains(|c: char| {
        matches!(
            c,
            '\n' | ';' | '|' | '&' | '<' | '>' | '$' | '`' | '\\' | '\'' | '"' | '(' | ')'
        )
    }) {
        return None;
    }
    let w: Vec<&str> = command.split_whitespace().collect();
    if w.len() < 3 || w[0] != interp || w[1] != "-m" {
        return None;
    }
    let module = w[2];
    lookup_on_path(module, path_env)?;
    let rest = w[3..].join(" ");
    Some(format!(
        "Rewritable without a human: `{module}` is an executable on PATH. Re-issue as `{module} \
         {rest}` instead of `{interp} -m {module}`."
    ))
}
