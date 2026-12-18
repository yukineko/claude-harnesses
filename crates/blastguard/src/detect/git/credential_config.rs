//! `git config` forms that remove, blank or edit the credential helper
//! (docs/specs/push-grant.md §3b-1, backlog 39e48b05). Split out of
//! `detect/git.rs` to keep it under the file-growth limit.
//!
//! DOES NOT PROVE: that the argv is a write at all — the caller combines this
//! with `config_argv_is_read`.

use super::super::words::first_shell_word;

/// True when `args` (the words after `git config`) must be stopped: an
/// unset / remove-section / replace-all or blanking write of a `credential.*`
/// key, or any `--edit` / `-e` / `edit` (which opens the whole config and
/// names no key). A plain set of a known-safe helper (`--global
/// credential.helper store`, user ruling 2026-11-07) is not matched.
///
/// Words are unquoted with `first_shell_word` but NOT `normalized_command`ed:
/// that keeps only the basename, turning `credential.https://h.com.helper`
/// into `h.com.helper`. A word that cannot be unquoted is used raw
/// (restrictive side).
pub(super) fn stops_credential_config(args: &[&str], read_only: bool) -> bool {
    let words: Vec<String> = args
        .iter()
        .map(|t| {
            first_shell_word(t)
                .unwrap_or_else(|| (*t).to_string())
                .to_ascii_lowercase()
        })
        .collect();
    let first = words.first().map(String::as_str);
    let edits = words.iter().any(|t| long_opt(t, "--edit") || t == "-e") || first == Some("edit");
    // bf9741d0: the bare section name `credential` (`--remove-section
    // credential`) names every helper at once.
    let mentions = words
        .iter()
        .any(|t| t == "credential" || t.starts_with("credential."));
    let removing = words.iter().any(|t| {
        [
            "--unset",
            "--unset-all",
            "--remove-section",
            "--replace-all",
        ]
        .iter()
        .any(|full| long_opt(t, full))
    }) || matches!(first, Some("unset" | "remove-section"));
    let blanks = words.iter().any(|t| t.is_empty());
    edits || (mentions && !read_only && (removing || blanks))
}

/// ebb70da7: git's option parser accepts any unique prefix of a long option
/// (`--unset-a`, `--remove-sec`, `--replace-a`). Match `word` as `full` or as
/// a prefix of it of at least 3 characters (`--` plus one letter). An
/// ambiguous prefix (`--un`) also matches: git would refuse it, and matching
/// errs to the restrictive side.
fn long_opt(word: &str, full: &str) -> bool {
    word.len() >= 3 && full.starts_with(word)
}
