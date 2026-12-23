//! Want 59289aad: `fde questions [TARGET] --out DIR` while a target is unratified
//! (split out of `gate.rs`, which is at its line cap).
//!
//! `fde questions` reads the registered spec and WRITES a customer-sendable
//! `questions.md` into DIR, so unlike `status` / `report` it cannot be on the
//! purely textual subcommand allowlist: `--out <target>/...` would be a write
//! into the unratified target. It is allowed only when ALL hold:
//!
//! * the command is exactly `fde questions [TARGET] --out DIR` or
//!   `fde questions [TARGET] --out=DIR` (either operand order), every character
//!   a space, a tab or a safe word char (no chain, pipe, redirect, `$(...)`,
//!   quote, glob), TARGET and DIR not starting with `-`; no `--out` -> not allowed;
//! * DIR, joined onto the payload cwd when relative and canonicalized (symlinks
//!   followed; a not-yet-existing tail is resolved through its nearest existing
//!   ancestor, a `..` or dangling symlink in that tail is a failure), lies
//!   outside every registered target, the fde state dir and `<home>/.fde`.
//!
//! Any resolution failure answers `false` (stay denied; CLAUDE.md §3).

use std::path::{Path, PathBuf};

use crate::target::ResolvedTarget;

use super::is_safe_word_char;

/// Canonicalize `p`; a missing tail goes through its nearest existing ancestor.
/// `None` when that cannot be determined (fail closed).
fn resolve(p: &Path) -> Option<PathBuf> {
    let mut cur = p.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            let mut out = c;
            out.extend(tail.iter().rev());
            return Some(out);
        }
        // A dangling symlink exists but does not resolve: unknowable target.
        if std::fs::symlink_metadata(&cur).is_ok() {
            return None;
        }
        // `file_name` is None for `..` and for the root: fail closed.
        tail.push(cur.file_name()?.to_os_string());
        if !cur.pop() {
            return None;
        }
    }
}

/// [`is_allowed_questions_out`] with the account home taken from the config.
pub fn allowed(command: &str, cwd: &Path, targets: &[ResolvedTarget], state: &Path) -> bool {
    let home = harness_core::config::account_home();
    is_allowed_questions_out(command, cwd, targets, state, home.as_deref())
}

/// Whether `command` is an allowed `fde questions` (see the module doc). `cwd`
/// is the payload cwd; `home` the account home (None: undeterminable -> false).
pub fn is_allowed_questions_out(
    command: &str,
    cwd: &Path,
    targets: &[ResolvedTarget],
    state: &Path,
    home: Option<&Path>,
) -> bool {
    let Some(home) = home else {
        return false;
    };
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return false;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    let ok = |w: &str| !w.is_empty() && !w.starts_with('-');
    let dir = match words.as_slice() {
        ["fde", "questions", "--out", d] | ["fde", "questions", "--out", d, _] => *d,
        ["fde", "questions", _, "--out", d] => *d,
        ["fde", "questions", d] | ["fde", "questions", _, d] if d.starts_with("--out=") => {
            &d["--out=".len()..]
        }
        _ => return false,
    };
    // Operand-shape check for every non-flag word (TARGET, DIR).
    let operands_ok = match words.as_slice() {
        ["fde", "questions", "--out", d] => ok(d),
        ["fde", "questions", "--out", d, t] => ok(d) && ok(t),
        ["fde", "questions", t, "--out", d] => ok(d) && ok(t),
        ["fde", "questions", d] => d.starts_with("--out=") && ok(dir),
        ["fde", "questions", t, d] => d.starts_with("--out=") && ok(dir) && ok(t),
        _ => false,
    };
    if !operands_ok {
        return false;
    }
    let raw = Path::new(dir);
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        cwd.join(raw)
    };
    let Some(dest) = resolve(&joined) else {
        return false;
    };
    let canon =
        |p: &Path| -> PathBuf { std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) };
    if targets.iter().any(|t| dest.starts_with(canon(&t.root))) {
        return false;
    }
    if dest.starts_with(canon(state)) {
        return false;
    }
    let env_home = harness_core::config::home();
    ![home, env_home.as_path()]
        .iter()
        .any(|h| dest.starts_with(canon(&h.join(".fde"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_missing_tail_uses_existing_ancestor_and_rejects_dotdot_and_dangling() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = base.join(format!("fde-qo-unit-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(resolve(&root.join("a/b")), Some(root.join("a/b")));
        assert_eq!(resolve(&root.join("nope/../x")), None);
        let dangling = root.join("dangling");
        std::os::unix::fs::symlink(root.join("missing-target"), &dangling).unwrap();
        assert_eq!(resolve(&dangling), None);
        assert_eq!(resolve(&dangling.join("sub")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
