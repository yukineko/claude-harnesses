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
    // cd8e9b98 (user ruling 2026-12-19 「repo-local の set を全部止める」):
    // any repo-local write of a `credential.*helper` key replaces the
    // push-grant helper, whatever the value. `--global` / `--system` keep the
    // 2026-11-07 known-safe list (judged by the exec-ban, not here).
    let non_local = words.iter().any(|t| t == "--global" || t == "--system");
    let writes_helper = words
        .iter()
        .any(|t| t.starts_with("credential.") && t.ends_with("helper"));
    edits
        || (mentions && !read_only && (removing || blanks))
        || (writes_helper && !read_only && !non_local)
}

/// cd8e9b98: is the whole git argv `rest` a `git config` line that the
/// credential rule stops? Called from `git_probe` BEFORE its exec-ban return:
/// a repo-local `git config credential.helper '!cmd'` is also an exec-ban
/// shape, and the exec-ban seen class is not kept by the 2026-12-08 mission
/// filter, so returning it made the write Allow.
pub(super) fn config_line_stops(rest: &[&str]) -> bool {
    let Some(i) = super::git_subcommand_index(rest) else {
        return false;
    };
    // 564ec877 (user ruling 2026-12-19 「止める」): a global `-c
    // credential[.<url>].helper=<any value>` swaps the helper for this git
    // call, bypassing the push-grant helper, whatever the subcommand.
    let inline_helper = super::git_global_config_assignments(&rest[..i])
        .iter()
        .any(|a| {
            let key = a.split('=').next().unwrap_or("").trim();
            let key = key.to_ascii_lowercase();
            key.starts_with("credential.") && key.ends_with("helper")
        });
    let args = &rest[i + 1..];
    inline_helper
        || (super::normalized_command(rest[i]) == "config"
            && stops_credential_config(args, super::config_argv_is_read(args)))
}

/// ebb70da7: git's option parser accepts any unique prefix of a long option
/// (`--unset-a`, `--remove-sec`, `--replace-a`). Match `word` as `full` or as
/// a prefix of it of at least 3 characters (`--` plus one letter). An
/// ambiguous prefix (`--un`) also matches: git would refuse it, and matching
/// errs to the restrictive side.
fn long_opt(word: &str, full: &str) -> bool {
    word.len() >= 3 && full.starts_with(word)
}
