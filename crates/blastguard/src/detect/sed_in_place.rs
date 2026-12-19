//! A plain in-place `sed` substitution, the one `sed` shape that runs no text
//! (backlog d5cddd53).

/// True when `words` (one simple command; quotes still on or already removed,
/// either is accepted) is a plain
/// `sed -i[SUFFIX] ['']  s<d>re<d>rep<d>[gpI0-9]  FILE...` (backlog d5cddd53):
/// ONE `s` command with no `e`/`w` flag
/// ([`super::heredoc_data::single_plain_substitution`]) edited in place on
/// literal files, each with an extension that is neither a non-shell code
/// extension (it could be the file just written) nor a script one
/// (`sh`/`bash`/`zsh`/`py`), and not extension-less. No option other than the
/// leading `-i`, so `-e`/`-f`/`-n`/`-s`/`--…` are refused. It runs no file and
/// changes no code file; a protected path it edits is still judged by the
/// sed rules, since the line stays in the text.
pub(crate) fn is_plain_sed_in_place(words: &[String]) -> bool {
    let words: Vec<&str> = words
        .iter()
        .map(|w| super::heredoc::unquote_data_file_target(w))
        .collect();
    let [head, flag, rest @ ..] = words.as_slice() else {
        return false;
    };
    let suffix_ok = flag.strip_prefix("-i").is_some_and(|sfx| {
        sfx.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
    });
    if *head != "sed" || !suffix_ok {
        return false;
    }
    // BSD spells the empty suffix as a separate empty word: `sed -i '' …`.
    let rest = match rest.split_first() {
        Some((w, tail)) if *flag == "-i" && w.is_empty() => tail,
        _ => rest,
    };
    let Some((script, files)) = rest.split_first() else {
        return false;
    };
    super::heredoc_data::single_plain_substitution(script)
        && !files.is_empty()
        && files.iter().all(|f| {
            let ext = std::path::Path::new(f).extension().and_then(|e| e.to_str());
            !f.starts_with('-')
                && super::heredoc::is_data_file_target_shape(f)
                && ext.is_some_and(|e| {
                    !super::heredoc::NON_SHELL_CODE_EXTENSIONS.contains(&e)
                        && !matches!(e, "sh" | "bash" | "zsh" | "py")
                })
        })
}
