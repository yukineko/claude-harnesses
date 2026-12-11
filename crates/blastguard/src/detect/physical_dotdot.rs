//! The PHYSICAL reading of `LINK/../x` operands (docs/specs/blastguard-policy.md section 0).
//!
//! The kernel resolves `..` against the directory a component REALLY is, after following every
//! symlink before it; the rest of blastguard collapses `..` as text. With `ulnk -> /usr/local`,
//! `rm -rf ulnk/../lib` deletes `/usr/lib`, not `lib` next to `ulnk`. [`physical_line`] writes the
//! line again with each such literal operand replaced by the path the kernel reaches (the existing
//! prefix resolved through the filesystem before each `..`); the caller judges that line as well,
//! and a Deny of either reading is the line's Deny. A line with no such operand, or whose
//! physical reading equals the spelled one, yields `None`: nothing differs, nothing extra is judged.
//! Only whole literal words of simple commands are read; a word it cannot read stays as written.

use super::ast::{analyze, Analysis, Value};
use std::path::{Component, Path, PathBuf};

/// The kernel's reading of `word` (`..` after symlinks), against `cwd` when relative; `None` when
/// the word has no `..` component or the reading equals the lexical one.
fn physical_word(word: &str, cwd: &str) -> Option<String> {
    if word.starts_with('-') || word.contains(['*', '?', '[', '$', '`', '~']) {
        return None;
    }
    if !word.split('/').any(|c| c == "..") {
        return None;
    }
    let start = if word.starts_with('/') {
        PathBuf::from("/")
    } else {
        PathBuf::from(cwd)
    };
    if !start.is_absolute() {
        return None;
    }
    let mut real = start;
    if let Ok(c) = std::fs::canonicalize(&real) {
        real = c;
    }
    let mut lexical = real.clone();
    for comp in Path::new(word).components() {
        match comp {
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                real.pop();
            }
            Component::Normal(n) => {
                real.push(n);
                if let Ok(c) = std::fs::canonicalize(&real) {
                    real = c;
                }
            }
        }
    }
    let physical = real.to_str()?.to_string();
    for comp in Path::new(word).components() {
        match comp {
            Component::ParentDir => {
                lexical.pop();
            }
            Component::Normal(n) => lexical.push(n),
            _ => {}
        }
    }
    let lexical = lexical.to_str()?.to_string();
    (physical != lexical).then_some(physical)
}

/// `command` with every literal operand that has a `..` after a symlink replaced by its physical
/// path (single-quoted), or `None` when no operand changes.
pub fn physical_line(command: &str, cwd: &str) -> Option<String> {
    let Analysis::Known(script) = analyze(command) else {
        return None;
    };
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for c in &script.commands {
        for w in c.argv.iter().skip(1) {
            let Value::Literal(v) = &w.value else {
                continue;
            };
            if command.get(w.span.clone()) != Some(w.raw.as_str()) {
                continue;
            }
            if let Some(p) = physical_word(v, cwd) {
                if !p.contains('\'') {
                    edits.push((w.span.start, w.span.end, format!("'{p}'")));
                }
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort();
    edits.dedup();
    let mut out = String::new();
    let mut at = 0;
    for (s, e, text) in edits {
        if s < at {
            return None;
        }
        out.push_str(&command[at..s]);
        out.push_str(&text);
        at = e;
    }
    out.push_str(&command[at..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::physical_line;

    #[test]
    fn a_symlink_before_dotdot_changes_the_reading() {
        let base = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("pd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::os::unix::fs::symlink(base.join("a/b"), base.join("lnk")).unwrap();
        let cwd = base.to_str().unwrap();
        let got = physical_line("rm -rf lnk/../x", cwd).unwrap();
        assert_eq!(got, format!("rm -rf '{}/a/x'", base.display()));
        assert_eq!(physical_line("rm -rf a/../x", cwd), None);
        assert_eq!(physical_line("rm -rf lnk/x", cwd), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
