//! fde-t16 R2: leaving an unratified target with `cd` (split out of `gate.rs`,
//! which is at its line cap).
//!
//! A Bash command that is exactly `cd <absolute path>` is allowed even when the
//! cwd is inside an unratified target, provided the path (1) is spelled with
//! safe word characters only (no quote, `$`, `~`, glob, chain), (2) has no `.`
//! or `..` component, (3) exists and is a directory, and (4) canonicalizes to a
//! place outside *every* registered target (each judged separately), the state
//! dir and `<home>/.fde/push-grants`. Anything undeterminable answers `false`
//! (stay denied). After the `cd` the cwd is outside the target, so later calls
//! are judged by their own cwd and words.
//!
//! `canonical_lenient` answers `Known` for a path that does not exist, so
//! existence is checked separately here with `std::fs::canonicalize`.

use std::path::{Path, PathBuf};

use crate::target::ResolvedTarget;

use super::is_safe_word_char;

/// Whether `command` is a `cd` that leaves the unratified target (see the
/// module doc). `home` is the account home (None: undeterminable -> false); the
/// `HOME`-based home is also protected.
pub fn is_allowed_cd_out(
    command: &str,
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
    let ["cd", path] = words.as_slice() else {
        return false;
    };
    if !path.starts_with('/') || path.split('/').any(|c| c == "." || c == "..") {
        return false;
    }
    let Ok(dest) = std::fs::canonicalize(path) else {
        return false;
    };
    if !dest.is_dir() {
        return false;
    }
    // Every protected place, canonicalized when it exists, else as recorded.
    let canon =
        |p: &Path| -> PathBuf { std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) };
    if targets.iter().any(|t| dest.starts_with(canon(&t.root))) {
        return false;
    }
    if dest.starts_with(canon(state)) {
        return false;
    }
    // The grants live under the account home; the plugin's own `home()` (env
    // `HOME`) is checked too, as the two can differ.
    let env_home = harness_core::config::home();
    ![home, env_home.as_path()]
        .iter()
        .any(|h| dest.starts_with(canon(&h.join(".fde").join("push-grants"))))
}
