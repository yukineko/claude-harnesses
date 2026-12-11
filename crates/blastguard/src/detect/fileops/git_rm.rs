//! `git rm` named-file operands, split out of `write_targets` (file-growth cap).

/// `git rm [-q|-f|--cached|-n] [--] <file>...` where every operand is a regular file or absent
/// with no glob or expansion character: git removes exactly those files (without `-r` it refuses
/// a directory), so they are judged as named paths instead of as the whole tree. Any other
/// option, a directory, a missing path or a pattern returns `None`: the whole-tree judgment
/// stays.
pub(super) fn rm_named_files(
    args: &[&str],
    cwd: &std::path::Path,
    named_files: &mut Vec<String>,
) -> Option<Vec<String>> {
    const PLAIN: &[&str] = &[
        "-q",
        "--quiet",
        "-f",
        "--force",
        "--cached",
        "-n",
        "--dry-run",
    ];
    let mut paths: Vec<&str> = Vec::new();
    let mut after_dd = false;
    for a in args {
        if after_dd {
            paths.push(a);
        } else if *a == "--" {
            after_dd = true;
        } else if a.starts_with('-') {
            if !PLAIN.contains(a) {
                return None;
            }
        } else {
            paths.push(a);
        }
    }
    if paths.is_empty() {
        return None;
    }
    let mut files: Vec<String> = Vec::new();
    for p in paths {
        if p.chars().any(|c| "*?[]{}$`~\\'\"!:".contains(c)) || p.starts_with(':') {
            return None;
        }
        let abs = cwd.join(p);
        match std::fs::symlink_metadata(&abs) {
            Ok(meta) if meta.is_file() => {}
            // Nothing there: `git rm` removes nothing and fails.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
        files.push(abs.to_string_lossy().into_owned());
    }
    named_files.extend(files.iter().cloned());
    Some(files)
}

/// True when the segment's command word (after `NAME=value` assignments) is `git` itself: no
/// `xargs`, `parallel`, `env`, `time`, `sudo` or other word in front that may add arguments or
/// run it elsewhere.
pub(in crate::detect) fn segment_starts_with_git(seg: &str) -> bool {
    seg.split_whitespace()
        .find(|w| !w.contains('=') || w.starts_with('='))
        .is_some_and(|w| w == "git")
}
