//! Existence of what a classification cites (R4, user ruling 2026-12-13 Q3).
//!
//! Observed at check time only: memgate does not re-check later, so a
//! mechanism deleted after the memory was written is not noticed (TOCTOU is a
//! documented limit, R11).
//!
//! The repo is the main working tree of the payload `cwd`'s git common dir
//! (same derivation as S4-M1, docs/DESIGN-autonomous-harness.md), and repo
//! existence is only checked when that repo's slug equals the memory dir's
//! slug. Anything that leaves existence unconfirmed (different slug, not a git
//! repo, git failing, `.backlog` unreadable) is an `ask`, never a pass. A
//! target that is confirmed missing is a deny.

use crate::fm::{Item, Kind};
use harness_core::boundary::run_with_timeout;
use harness_core::verdict::Determination;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug)]
pub enum Repo {
    Root(PathBuf),
    /// Why the repo could not be established for this memory dir.
    Unconfirmed(String),
}

/// The `<slug>` S4-M1 derives from a main working tree path.
pub fn slug_of(p: &Path) -> String {
    p.to_string_lossy().replace(['/', '.'], "-")
}

pub fn resolve_repo(cwd: Option<&str>, mem_slug: &str) -> Repo {
    let cwd: PathBuf = match cwd {
        Some(c) if !c.is_empty() => PathBuf::from(c),
        _ => match std::env::current_dir() {
            Ok(d) => d,
            Err(e) => return Repo::Unconfirmed(format!("cwd を取得できません: {e}")),
        },
    };
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(&cwd)
        .args(["rev-parse", "--git-common-dir"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(std::process::Stdio::null());
    let out = match run_with_timeout(&mut cmd, Duration::from_secs(5)) {
        Determination::Known(o) => o,
        Determination::Undetermined(u) => {
            return Repo::Unconfirmed(format!("git を実行できません ({u})"))
        }
    };
    let common = match out.stdout_on_success() {
        Determination::Known(s) => s,
        Determination::Undetermined(u) => {
            return Repo::Unconfirmed(format!(
                "cwd {} は git 管理外か common dir を解決できません ({u})",
                cwd.display()
            ))
        }
    };
    let common = common.trim();
    if common.is_empty() {
        return Repo::Unconfirmed("git common dir が空です".to_string());
    }
    let common = if Path::new(common).is_absolute() {
        PathBuf::from(common)
    } else {
        cwd.join(common)
    };
    let common = match std::fs::canonicalize(&common) {
        Ok(c) => c,
        Err(e) => {
            return Repo::Unconfirmed(format!("{}: {e}", common.display()));
        }
    };
    let main = match (common.file_name(), common.parent()) {
        (Some(n), Some(parent)) if n == ".git" => parent.to_path_buf(),
        _ => {
            return Repo::Unconfirmed(format!(
                "git common dir {} は `.git` ではなく main working tree を導出できません",
                common.display()
            ))
        }
    };
    let want = slug_of(&main);
    if !want.eq_ignore_ascii_case(mem_slug) {
        return Repo::Unconfirmed(format!(
            "memory dir の slug `{mem_slug}` と cwd の repo の slug `{want}` が一致しません"
        ));
    }
    Repo::Root(main)
}

#[derive(Debug, Default)]
pub struct Checked {
    /// Confirmed missing / out of range.
    pub denies: Vec<String>,
    /// Existence could not be confirmed.
    pub asks: Vec<String>,
}

fn exists(p: &Path) -> Result<bool, String> {
    p.try_exists().map_err(|e| format!("{}: {e}", p.display()))
}

fn check_mechanism(root: &Path, target: &str, out: &mut Checked) {
    let head = target.split_whitespace().next().unwrap_or("");
    let (path_part, line) = match head.rsplit_once(':') {
        Some((p, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
            // Digits that do not fit a usize are certainly beyond the file.
            (p, Some(n.parse::<usize>().unwrap_or(usize::MAX)))
        }
        _ => (head, None),
    };
    let path_shaped = path_part.contains('/') || path_part.contains('.');
    if !path_shaped {
        // `<hook name>`: the first token is a crate name.
        let ok_name = !path_part.is_empty()
            && path_part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok_name {
            out.denies
                .push(format!("mechanism `{target}` の crate 名が不正です"));
            return;
        }
        match exists(&root.join("crates").join(path_part)) {
            Ok(true) => {}
            Ok(false) => out.denies.push(format!(
                "mechanism `{target}`: crates/{path_part}/ が存在しません"
            )),
            Err(e) => out.asks.push(e),
        }
        return;
    }
    let file = root.join(path_part);
    match std::fs::metadata(&file) {
        Ok(m) if m.is_file() => {}
        Ok(_) => {
            out.denies.push(format!(
                "mechanism `{target}`: {path_part} はファイルではありません"
            ));
            return;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out.denies.push(format!(
                "mechanism `{target}`: {path_part} が repo に存在しません"
            ));
            return;
        }
        Err(e) => {
            out.asks.push(format!("{}: {e}", file.display()));
            return;
        }
    }
    if let Some(n) = line {
        match std::fs::read(&file) {
            Ok(bytes) => {
                let lines = String::from_utf8_lossy(&bytes).lines().count();
                if n == 0 || n > lines {
                    out.denies.push(format!(
                        "mechanism `{target}`: {path_part} は {lines} 行しかなく、行 {n} は範囲外です"
                    ));
                }
            }
            Err(e) => out.asks.push(format!("{}: {e}", file.display())),
        }
    }
}

fn backlog_has(root: &Path, id: &str, out: &mut Checked) {
    let mut found = false;
    let mut readable = 0usize;
    let mut why: Vec<String> = Vec::new();
    for name in ["tasks.toml", "tasks.done.toml"] {
        let p = root.join(".backlog").join(name);
        match std::fs::read_to_string(&p) {
            Ok(text) => {
                readable += 1;
                if text.lines().any(|l| line_has_id(l, id)) {
                    found = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => why.push(format!("{}: {e}", p.display())),
        }
    }
    if found {
        return;
    }
    if !why.is_empty() {
        out.asks.extend(why);
    } else if readable == 0 {
        out.asks.push(format!(
            "{}/.backlog に tasks.toml も tasks.done.toml もありません",
            root.display()
        ));
    } else {
        out.denies.push(format!(
            "backlog id `{id}` が tasks.toml にも tasks.done.toml にもありません"
        ));
    }
}

fn line_has_id(line: &str, id: &str) -> bool {
    let Some(rest) = line.trim().strip_prefix("id") else {
        return false;
    };
    let Some(val) = rest.trim_start().strip_prefix('=') else {
        return false;
    };
    val.trim().trim_matches(|c| c == '"' || c == '\'') == id
}

/// Check every item of a classification against the repo.
pub fn check_items(items: &[Item], repo: &Repo) -> Checked {
    let mut out = Checked::default();
    if items.is_empty() {
        return out;
    }
    let root = match repo {
        Repo::Root(r) => r,
        Repo::Unconfirmed(why) => {
            out.asks.push(why.clone());
            return out;
        }
    };
    for it in items {
        match it.kind {
            Kind::Doc => {
                let path = it.target.split('#').next().unwrap_or("");
                match exists(&root.join(path)) {
                    Ok(true) => {}
                    Ok(false) => out.denies.push(format!(
                        "doc `{}`: {path} が repo に存在しません",
                        it.target
                    )),
                    Err(e) => out.asks.push(e),
                }
            }
            Kind::Mechanism => check_mechanism(root, &it.target, &mut out),
            Kind::Backlog => backlog_has(root, &it.target, &mut out),
        }
    }
    out
}

/// `supersedes` names must exist in the same memory dir (no repo needed).
pub fn check_supersedes(names: &[String], mem_root: &Path) -> Checked {
    let mut out = Checked::default();
    for n in names {
        let base = n.strip_suffix(".md").unwrap_or(n);
        let mut hit = false;
        for cand in [n.clone(), format!("{base}.md")] {
            match exists(&mem_root.join(&cand)) {
                Ok(true) => hit = true,
                Ok(false) => {}
                Err(e) => {
                    out.denies
                        .push(format!("supersedes `{n}` を確認できません (判定不能): {e}"));
                    hit = true;
                }
            }
        }
        if !hit {
            out.denies.push(format!(
                "supersedes `{n}` が同じ memory ディレクトリに存在しません"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_line_matching_is_exact() {
        assert!(line_has_id("id = \"cf02732d\"", "cf02732d"));
        assert!(!line_has_id("id = \"cf02732d0\"", "cf02732d"));
        assert!(!line_has_id("title = \"id = cf02732d\"", "cf02732d"));
    }

    #[test]
    fn slug_replaces_slash_and_dot() {
        assert_eq!(slug_of(Path::new("/a/.b/c")), "-a--b-c");
    }
}
