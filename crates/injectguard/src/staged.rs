//! `injectguard staged` (want 33696f36, user ruling 2026-12-24): the
//! commit-time prompt-injection gate, ported case for case from
//! the former `scripts/oracles/prompt_injection_oracle.py --staged` (+ `scripts/staged_scope.py`; the Python gate is deleted, stage 2).
//!
//! Exit 0 = clean / nothing staged in scope, 1 = findings, 2 = cannot
//! determine (staged set unreadable, git failure, zero prompt assets tracked,
//! pattern compile failure, panic). Exit 2 is never a milder 0.

use crate::patterns;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Prompt-carrying assets (Python `TARGET_GLOBS`), relative to the repo root.
const TARGET_GLOBS: &[&str] = &[
    "crates/*/skills/**/SKILL.md",
    "crates/*/skills/**/*.md",
    "crates/*/agents/*.md",
    "crates/*/hooks/hooks.json",
    "CLAUDE.md",
    ".compass/**/*.md",
    ".compass/**/*.toml",
    "docs/**/*.md",
    ".claude/**/*.md",
    ".claude/**/*.json",
];

const RC_OK: i32 = 0;
const RC_FINDINGS: i32 = 1;
const RC_UNDETERMINED: i32 = 2;

fn undetermined(why: &str) -> i32 {
    eprintln!("injectguard: UNDETERMINED, cannot determine a verdict ({why}); blocking rather than reporting clean.");
    RC_UNDETERMINED
}

/// Entry point; the returned value is the process exit code.
pub fn run() -> i32 {
    match std::panic::catch_unwind(run_inner) {
        Ok(rc) => rc,
        Err(_) => undetermined("the scanner crashed"),
    }
}

fn git(top: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(top)
        .args(args)
        .output()
        .map_err(|e| format!("git could not be executed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`git {}` exited {}: {}",
            args.join(" "),
            out.status
                .code()
                .map_or("by signal".to_string(), |c| c.to_string()),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

fn repo_top() -> Result<PathBuf, String> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| format!("git could not be executed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "not inside a git work tree: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let s = String::from_utf8(out.stdout).map_err(|e| format!("repo root is not UTF-8: {e}"))?;
    Ok(PathBuf::from(s.trim_end_matches('\n')))
}

/// `git diff --cached --name-only -z --no-renames` (index vs HEAD).
fn staged_paths(top: &Path) -> Result<BTreeSet<String>, String> {
    let raw = git(
        top,
        &["diff", "--cached", "--name-only", "-z", "--no-renames"],
    )?;
    let s = String::from_utf8(raw).map_err(|e| format!("staged path list is not UTF-8: {e}"))?;
    Ok(s.split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect())
}

fn tracked_paths(top: &Path) -> Result<Vec<String>, String> {
    let raw = git(top, &["ls-files", "-z"])?;
    Ok(String::from_utf8_lossy(&raw)
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect())
}

/// One path component against a glob component (`*` = any run of chars).
fn seg_match(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// pathlib-style glob over components: `**` = zero or more directories.
fn glob_match(pat: &[&str], path: &[&str]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => {
            // `**` consumes directories only, never the final (file) component.
            (0..path.len()).any(|k| glob_match(rest, &path[k..]))
        }
        Some((p, rest)) => match path.split_first() {
            Some((s, tail)) => seg_match(p, s) && glob_match(rest, tail),
            None => false,
        },
    }
}

fn is_target(rel: &str) -> bool {
    let comps: Vec<&str> = rel.split('/').collect();
    TARGET_GLOBS.iter().any(|g| {
        let pat: Vec<&str> = g.split('/').collect();
        glob_match(&pat, &comps)
    })
}

/// Sort key matching Python `Path` ordering (component-wise, not string-wise).
fn path_key(rel: &str) -> Vec<&str> {
    rel.split('/').collect()
}

/// 1-based line numbers of the working-tree file that differ from HEAD
/// (`git diff HEAD -U0`), and whether the diff could be determined at all.
fn added_lines(top: &Path, rel: &str) -> (BTreeSet<usize>, bool) {
    let Ok(raw) = git(top, &["diff", "HEAD", "--no-color", "-U0", "--", rel]) else {
        return (BTreeSet::new(), false);
    };
    let text = String::from_utf8_lossy(&raw);
    let mut added = BTreeSet::new();
    let mut lineno = 0usize;
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@@ -") {
            // `@@ -a[,b] +c[,d] @@`
            let Some(plus) = rest.split(" +").nth(1) else {
                continue;
            };
            let digits: String = plus.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(n) = digits.parse::<usize>() {
                lineno = n;
                in_hunk = true;
            }
            continue;
        }
        if !in_hunk {
            continue; // `diff --git` / `index` / `---` / `+++` header
        }
        if line.starts_with('+') {
            added.insert(lineno);
            lineno += 1;
        } else if line.starts_with('-') || line.starts_with('\\') {
            // removed line / "\ No newline at end of file": no new-file line
        } else {
            lineno += 1;
        }
    }
    (added, true)
}

/// (line, text, category); `line == None` is the `?` location.
type Finding = (Option<usize>, String, &'static str);

fn scan_file(top: &Path, rel: &str) -> Result<Vec<Finding>, String> {
    let raw = match std::fs::read(top.join(rel)) {
        Ok(b) => b,
        Err(e) => {
            return Ok(vec![(
                None,
                format!("cannot read prompt asset: {e}"),
                "unreadable-asset",
            )])
        }
    };
    let (added, diff_available) = added_lines(top, rel);
    let mut findings: Vec<Finding> = Vec::new();
    let text = match String::from_utf8(raw) {
        Ok(t) => t,
        Err(e) => {
            findings.push((
                None,
                "prompt asset is not valid UTF-8 (scanned lossily)".to_string(),
                "non-utf8-asset",
            ));
            String::from_utf8_lossy(e.as_bytes()).into_owned()
        }
    };
    let lines = patterns::py_splitlines(&text);
    for (n, line, cat) in patterns::scan_lines_commit(&lines, &added, diff_available)? {
        findings.push((Some(n), line, cat));
    }
    Ok(findings)
}

fn run_inner() -> i32 {
    let top = match repo_top() {
        Ok(t) => t,
        Err(e) => return undetermined(&e),
    };
    let staged = match staged_paths(&top) {
        Ok(s) => s,
        Err(e) => return undetermined(&format!("the staged set could not be read: {e}")),
    };
    let tracked = match tracked_paths(&top) {
        Ok(t) => t,
        Err(e) => return undetermined(&format!("`git ls-files` failed: {e}")),
    };
    let mut files: Vec<String> = tracked
        .into_iter()
        .filter(|p| is_target(p) && top.join(p).is_file())
        .collect();
    files.sort_by(|a, b| path_key(a).cmp(&path_key(b)));
    // Empty discovery is not a pass: a real checkout always tracks prompt
    // assets (CLAUDE.md is one), so zero means discovery broke.
    if files.is_empty() {
        return undetermined(
            "prompt-asset discovery found ZERO files to scan; empty/corrupt index, \
             fresh checkout, not a repo checkout, or the target globs no longer match the tree",
        );
    }
    files.retain(|p| staged.contains(p));
    if files.is_empty() {
        println!("injectguard: nothing staged is in scope — no file to judge.");
        return RC_OK;
    }
    let mut total = 0usize;
    for rel in &files {
        let findings = match scan_file(&top, rel) {
            Ok(f) => f,
            Err(e) => return undetermined(&format!("scanning {rel}: {e}")),
        };
        for (loc, text, cat) in findings {
            let loc = loc.map_or("?".to_string(), |n| n.to_string());
            println!("{rel}:{loc}: [{cat}] {}", patterns::py_strip(&text));
            total += 1;
        }
    }
    if total > 0 {
        eprintln!(
            "\ninjectguard: {total} suspicious line(s) in prompt assets. If any is a legitimate defense, frame it under a prompt-injection/untrusted heading or add a defense marker nearby."
        );
        return RC_FINDINGS;
    }
    println!(
        "injectguard: prompt assets clean ({} scanned, no planted injection detected).",
        files.len()
    );
    RC_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_follow_pathlib_semantics() {
        for ok in [
            "CLAUDE.md",
            "docs/a.md",
            "docs/x/y/a.md",
            ".compass/charter.md",
            ".compass/x/s.toml",
            ".claude/a/b.json",
            "crates/c/skills/s/SKILL.md",
            "crates/c/skills/a.md",
            "crates/c/agents/a.md",
            "crates/c/hooks/hooks.json",
        ] {
            assert!(is_target(ok), "{ok}");
        }
        for no in [
            "docs/a.txt",
            "crates/c/agents/x/a.md",
            "crates/c/hooks/other.json",
            "crates/c/x/skills/a.md",
            "README.md",
            "docs",
        ] {
            assert!(!is_target(no), "{no}");
        }
    }
}
