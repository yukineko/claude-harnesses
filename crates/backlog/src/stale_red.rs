//! `backlog done` stale-RED-ignore guard (backlog 339488f5).
//!
//! A repro test parked behind `#[ignore = "RED(<id>) ..."]` is skipped by the
//! normal suite. Closing the item while that attribute remains leaves the
//! fix's proof permanently skipped. So `done` refuses while any
//! `crates/*/tests/**/*.rs` or `scripts/**` file carries an `#[ignore`
//! attribute whose text names exactly this id as `RED(<id>)` or `RED: <id>`.
//!
//! Fail-closed (CLAUDE.md §3): a directory or file that exists but cannot be
//! read or listed is a refusal, never "nothing found". A directory that does
//! not exist is genuinely absent and is skipped. Symlinks are not followed.

use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};

/// How many lines an `#[ignore ...]` attribute may span while we look for
/// its closing `]`.
const ATTR_SPAN: usize = 8;

/// Refuse when a stale `RED` ignore for `id` remains under `root`.
pub fn refuse_if_stale(root: &Path, id: &str) -> Result<()> {
    let mut files = Vec::new();
    let crates = root.join("crates");
    for entry in list_dir(&crates)? {
        let tests = entry.join("tests");
        collect(&tests, true, &mut files)?;
    }
    collect(&root.join("scripts"), false, &mut files)?;
    for f in files {
        let bytes = std::fs::read(&f).map_err(|e| {
            anyhow!(
                "refused: cannot scan {} for a stale RED ignore: {e}",
                f.display()
            )
        })?;
        let text = String::from_utf8_lossy(&bytes);
        if let Some(line) = find_stale(&text, id) {
            let rel = f.strip_prefix(root).unwrap_or(&f);
            bail!(
                "refused: {}:{line} still carries an `#[ignore` attribute naming RED({id}); the \
                 fix's proof is skipped by the normal suite. Remove that `#[ignore ...]` \
                 attribute (the test must run and pass), then re-run `backlog done {id}`",
                rel.display()
            );
        }
    }
    Ok(())
}

/// Entries of `dir`; an absent dir is empty, any other failure is an error.
fn list_dir(dir: &Path) -> Result<Vec<PathBuf>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => bail!(
            "refused: cannot list {} to scan for a stale RED ignore: {e}",
            dir.display()
        ),
    };
    let mut out = Vec::new();
    for ent in rd {
        let ent = ent.map_err(|e| {
            anyhow!(
                "refused: cannot list {} to scan for a stale RED ignore: {e}",
                dir.display()
            )
        })?;
        out.push(ent.path());
    }
    out.sort();
    Ok(out)
}

fn collect(dir: &Path, rs_only: bool, out: &mut Vec<PathBuf>) -> Result<()> {
    for p in list_dir(dir)? {
        let md = std::fs::symlink_metadata(&p).map_err(|e| {
            anyhow!(
                "refused: cannot stat {} for the stale RED ignore scan: {e}",
                p.display()
            )
        })?;
        if md.is_dir() {
            collect(&p, rs_only, out)?;
        } else if md.is_file() && (!rs_only || p.extension().is_some_and(|x| x == "rs")) {
            out.push(p);
        }
    }
    Ok(())
}

/// 1-based line of the first `#[ignore` or `#[cfg_attr(.., ignore ..)]`
/// attribute naming `id`, if any.
fn find_stale(text: &str, id: &str) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        let (at, close) = match (l.find("#[ignore"), l.find("#[cfg_attr(")) {
            (Some(a), _) => (a, "]"),
            (None, Some(a)) => (a, ")]"),
            (None, None) => continue,
        };
        let mut attr = String::from(&l[at..]);
        let mut j = i;
        while !attr.contains(close) && j + 1 < lines.len() && j - i < ATTR_SPAN {
            j += 1;
            attr.push('\n');
            attr.push_str(lines[j]);
        }
        let is_ignore = close == "]" || attr.contains("ignore");
        if is_ignore && names_id(&attr, id) {
            return Some(i + 1);
        }
    }
    None
}

fn names_id(attr: &str, id: &str) -> bool {
    if attr.contains(&format!("RED({id})")) {
        return true;
    }
    let needle = format!("RED: {id}");
    let mut from = 0;
    while let Some(p) = attr[from..].find(&needle) {
        let end = from + p + needle.len();
        let boundary = attr[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if boundary {
            return true;
        }
        from = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_id_only() {
        assert!(names_id("#[ignore = \"RED(abc12345) x\"]", "abc12345"));
        assert!(names_id("#[ignore = \"RED: abc12345 x\"]", "abc12345"));
        assert!(!names_id("#[ignore = \"RED(abc123456) x\"]", "abc12345"));
        assert!(!names_id("#[ignore = \"RED: abc123456\"]", "abc12345"));
    }

    #[test]
    fn multiline_attribute() {
        let t = "#[ignore =\n  \"RED(abc12345)\"]\nfn f() {}\n";
        assert_eq!(find_stale(t, "abc12345"), Some(1));
        assert_eq!(
            find_stale("fn f() { /* RED(abc12345) */ }", "abc12345"),
            None
        );
    }
}
