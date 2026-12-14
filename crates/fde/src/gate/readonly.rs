//! fde-t16 R1: read-only `fde` calls (`--version` / `-V` / `--help` / `-h` /
//! `help`) are allowed even while a target is unratified (split out of
//! `gate.rs`, which is at its line cap).
//!
//! Exact match only: every character is a space, a tab or a safe word
//! character (so no redirect, chain, substitution, quote or env prefix can
//! ride along), and the words are exactly `<fde> <one of the five words>`.
//! `<fde>` is the bare `fde` or an installed plugin binary's absolute path
//! ([`super::is_installed_fde_bin`]); `./fde` and other absolute paths are not.

use super::{is_installed_fde_bin, is_safe_word_char};

/// The single words that make an `fde` call read-only.
const READONLY_WORDS: &[&str] = &["--version", "-V", "--help", "-h", "help"];

/// Whether `command` is exactly `fde <READONLY_WORD>` (see the module doc).
pub fn is_allowed_fde_readonly(command: &str) -> bool {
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
    match words.as_slice() {
        [cmd, word] => {
            READONLY_WORDS.contains(word) && (*cmd == "fde" || is_installed_fde_bin(cmd))
        }
        _ => false,
    }
}
