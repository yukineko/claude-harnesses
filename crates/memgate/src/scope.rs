//! Which tool calls memgate inspects (R1): a file target under
//! `<home>/.claude/projects/<slug>/memory/` (any slug, any depth).
//!
//! The path is compared in two spellings and the UNION is inspected (the
//! restrictive direction): the lexical one (`~/` expanded, `.` / `..` /
//! duplicate slashes folded) and the physical one (every symlink on the way
//! resolved, `..` applied to the resolved directory). The comparison is ASCII
//! case-insensitive over the whole path, home included (macOS filesystems fold
//! case; same rule as blastguard's `exclude::is_transcript_path`).
//!
//! A path that cannot be resolved and that still names both a
//! `.claude/projects` pair and a `memory` component is `Undetermined`, never
//! out of scope.

use std::path::{Path, PathBuf};

/// A file target inside a memory directory.
#[derive(Debug, Clone)]
pub struct Target {
    /// `<home>/.claude/projects/<slug>/memory`, in the spelling of the call.
    pub mem_root: PathBuf,
    /// The `<slug>` component, in the spelling of the call.
    pub slug: String,
    /// Components below `mem_root` (empty when the call names the dir itself).
    pub rel: Vec<String>,
}

impl Target {
    pub fn path(&self) -> PathBuf {
        let mut p = self.mem_root.clone();
        for c in &self.rel {
            p.push(c);
        }
        p
    }

    /// Exactly `MEMORY.md` directly in the memory dir (case-sensitive).
    pub fn is_index(&self) -> bool {
        self.rel.len() == 1 && self.rel.first().is_some_and(|c| c == "MEMORY.md")
    }
}

#[derive(Debug)]
pub enum Scope {
    /// Not a memory-dir target: memgate says nothing.
    Out,
    In(Target),
    /// Could not be placed, and the spelling names a memory dir.
    Undetermined(String),
}

fn lexical(abs: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for c in abs.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            _ => out.push(c.to_string()),
        }
    }
    Some(out)
}

fn physical(abs: &str) -> Result<Vec<String>, String> {
    let mut cur = PathBuf::from("/");
    for c in abs.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                cur.pop();
            }
            _ => {
                cur.push(c);
                match std::fs::symlink_metadata(&cur) {
                    Ok(m) if m.file_type().is_symlink() => {
                        cur = std::fs::canonicalize(&cur)
                            .map_err(|e| format!("{}: {e}", cur.display()))?;
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("{}: {e}", cur.display())),
                }
            }
        }
    }
    Ok(cur
        .to_string_lossy()
        .split('/')
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect())
}

fn comps_of(p: &str) -> Vec<String> {
    p.split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .map(str::to_string)
        .collect()
}

/// Home spellings to anchor on: as given and, when it resolves, canonical.
fn home_spellings(home: &Path) -> Vec<Vec<String>> {
    let s = home.to_string_lossy().into_owned();
    let mut v = vec![comps_of(&s)];
    if let Ok(c) = std::fs::canonicalize(home) {
        let cc = comps_of(&c.to_string_lossy());
        if !v.contains(&cc) {
            v.push(cc);
        }
    }
    v
}

/// Index of the slug component when `comps` is a path inside some
/// `<home>/.claude/projects/<slug>/memory`.
fn slug_index(comps: &[String], homes: &[Vec<String>]) -> Option<usize> {
    for h in homes {
        let n = h.len();
        if comps.len() < n + 4 {
            continue;
        }
        let head_ok = h.iter().zip(comps).all(|(a, b)| a.eq_ignore_ascii_case(b));
        if head_ok
            && comps[n].eq_ignore_ascii_case(".claude")
            && comps[n + 1].eq_ignore_ascii_case("projects")
            && comps[n + 3].eq_ignore_ascii_case("memory")
        {
            return Some(n + 2);
        }
    }
    None
}

fn names_memory_dir(raw: &str) -> bool {
    let c = comps_of(raw);
    let pair = c
        .windows(2)
        .any(|w| w[0].eq_ignore_ascii_case(".claude") && w[1].eq_ignore_ascii_case("projects"));
    pair && c.iter().any(|x| x.eq_ignore_ascii_case("memory"))
}

fn target_of(comps: &[String], idx: usize) -> Target {
    let mut root = PathBuf::from("/");
    for c in &comps[..=idx + 1] {
        root.push(c);
    }
    Target {
        mem_root: root,
        slug: comps[idx].clone(),
        rel: comps[idx + 2..].to_vec(),
    }
}

/// Place `raw` (a `file_path` / `notebook_path`) relative to `home` and, for a
/// relative spelling, `cwd`.
pub fn classify(raw: &str, cwd: Option<&str>, home: &Path) -> Scope {
    let home_str = home.to_string_lossy();
    let expanded: String = if let Some(rest) = raw.strip_prefix("~/") {
        format!("{}/{rest}", home_str.trim_end_matches('/'))
    } else if raw == "~" {
        home_str.to_string()
    } else if raw.starts_with('/') {
        raw.to_string()
    } else {
        match cwd {
            Some(c) if c.starts_with('/') => format!("{}/{raw}", c.trim_end_matches('/')),
            _ => {
                return if names_memory_dir(raw) {
                    Scope::Undetermined(format!(
                        "相対パス {raw} を解決する cwd がなく、memory ディレクトリを指すかどうか判定不能"
                    ))
                } else {
                    Scope::Out
                };
            }
        }
    };
    let homes = home_spellings(home);
    let lex = lexical(&expanded);
    let phys = physical(&expanded);
    let lex_idx = lex.as_ref().and_then(|c| slug_index(c, &homes));
    let phys_idx = phys.as_ref().ok().and_then(|c| slug_index(c, &homes));
    match (&phys, phys_idx, &lex, lex_idx) {
        (Ok(pc), Some(i), _, _) => Scope::In(target_of(pc, i)),
        (_, _, Some(lc), Some(i)) => Scope::In(target_of(lc, i)),
        _ => {
            let unresolved = lex.is_none() || phys.is_err();
            if unresolved && names_memory_dir(&expanded) {
                let why = match &phys {
                    Err(e) => e.clone(),
                    Ok(_) => "`..` が根を越える".to_string(),
                };
                Scope::Undetermined(format!(
                    "パス {raw} を解決できず ({why})、memory ディレクトリ内かどうか判定不能"
                ))
            } else {
                Scope::Out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_folds_dots_and_dotdot() {
        assert_eq!(
            lexical("/a/./b//c/../d"),
            Some(vec!["a".into(), "b".into(), "d".into()])
        );
        assert_eq!(lexical("/../a"), None);
    }

    #[test]
    fn dir_itself_has_empty_rel() {
        let home = Path::new("/h");
        match classify("/h/.claude/projects/-x/memory", None, home) {
            Scope::In(t) => assert!(t.rel.is_empty()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sibling_of_memory_is_out() {
        let home = Path::new("/h");
        assert!(matches!(
            classify("/h/.claude/projects/-x/sess.jsonl", None, home),
            Scope::Out
        ));
        assert!(matches!(
            classify("/h/.claude/projects/-x/memory/../sess.jsonl", None, home),
            Scope::Out
        ));
    }
}
