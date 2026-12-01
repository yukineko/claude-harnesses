//! Whole-tree staging: `git add -A` / `--all` / `-u` / `.` and `git commit -a`
//! (backlog e9325654; memory `condukt-operator-gotchas`, "Committing workers
//! must not touch foreign dirty files"). In a working tree that other sessions
//! also edit, staging "everything" sweeps their uncommitted work into this
//! session's commit. Staging explicit paths is not reported.
//!
//! gitsub-migrate (2026-12-02): this module is a FACT producer. It reads the
//! command's argv and reports a class word ([`Adj`]: `stage_sweep` /
//! `stage_undetermined`) or nothing; `rules/git.toml` (`git-stage-sweep`,
//! `git-stage-undetermined`) maps the word to the outcome.
//!
//! The class is purely about the command's argv; it does not depend on
//! WHICH repository git acts on. So the git globals before the subcommand
//! (`-C DIR`, `--git-dir`, `--work-tree`, `-c k=v`) do not change it, and no
//! repository probe runs: a sweep is a sweep in any checkout. There is no
//! linked-worktree exemption either — the memory rule is addressed to every
//! committing worker, worktree workers included.
//!
//! A word is reported (the rules refuse; never a pass) when:
//!
//! * `git add` / `git stage` (its synonym) has `-A`, `--all`,
//!   `--no-ignore-removal`, `-u`, `--update` or `--renormalize` (which implies
//!   `-u`) with NO pathspec: each stages every change in the whole tree
//!   (`-u`: every tracked modification, foreign edits included). With a
//!   pathspec they are limited to it, and the pathspec is judged instead.
//! * `git commit` has `-a` / `--all`, alone or in any short-option cluster
//!   (`-am`, `-va`), with or without a pathspec (with one, git refuses the
//!   combination and nothing is committed — the refusal costs nothing there).
//!   Short options are parsed the way git's parse-options does: in `-mfoo` /
//!   `-Ffile` / `-Cref` / `-cref` / `-tfile` the rest of the cluster is the
//!   value, and `-u<mode>` / `-S<keyid>` take an optional stuck value, so an
//!   `a` there is not the flag.
//! * any pathspec of `add`/`stage`/`commit` is whole-tree: one whose path
//!   components are all `.` / `..` (the current directory or an ancestor —
//!   `.`, `./`, `..`), one starting with `:` (pathspec magic: `:/` is the
//!   repository root, `:!x` / `:^x` mean "everything except x", and the other
//!   magic words are not modelled), or one holding a glob character
//!   (`*`, `?`, `[`) that is NOT confined to a literal directory (git matches
//!   a pathspec as a glob even when the shell did not expand it, so `'*'`,
//!   `'*.rs'`, `*` and `./*.rs` are not explicit paths). User ruling
//!   2026-11-18: a glob whose text before the first glob character holds a
//!   `/`-separated literal directory — relative, no component empty, `.` or
//!   `..`, not starting with `:` or `-`, and no `..` component anywhere —
//!   (`crates/x/tests/backlog_*.rs`, quoted or not) can only name paths under
//!   that directory, both as the shell expands it and as git matches it, so
//!   it is judged like the explicit directory pathspec `git add src/` (not
//!   reported; see `glob_bounded_by_literal_dir`). `git commit <pathspec>`
//!   commits the current content of every tracked file the pathspec matches,
//!   so a whole-tree pathspec there is the same sweep as `-a`.
//! * `--pathspec-from-file`: the paths are not on the command line.
//! * a long option abbreviation that could be one of the above (`--al`,
//!   `--up`, `--ren`): git accepts any unambiguous prefix, and an ambiguous
//!   one is resolved to the restrictive side.
//! * the argv cannot be determined (CLAUDE.md §3): an unclosed quote or
//!   substitution, a backslash before whitespace other than a newline (a
//!   backslash-newline in the raw segment is a line continuation the shell
//!   removes, so `git add \` / `  a \` / `  b` is `git add a b`; once the
//!   tokens had to be re-joined with spaces, see `raw_args`, it is not known
//!   to have been one; a `\` that ENDS the text adds nothing — the reading
//!   being judged split at a continuation there, and the line-continuation
//!   reading judges the joined argv with every reading, see
//!   `readings::every_reading`), an unknown option or short
//!   flag, a word whose content is a runtime expansion (`$VAR`, `$(…)`,
//!   `` `…` ``, `$'…'`, a leading `~`) in a flag or pathspec position, or an
//!   unquoted expansion / brace list anywhere, or an unquoted glob anywhere
//!   that is not confined to a literal directory as above (the shell may
//!   split it into extra words, e.g. `-m *` passes every file as a
//!   pathspec). An
//!   expansion INSIDE double quotes as the value of a value-taking option
//!   (`-m "$(cat <<'EOF' … EOF)"`) is one word git consumes as the value and
//!   is not reported.
//!
//! Residual, measured as not covered: an explicit directory pathspec
//! (`git add src/`, or an absolute path naming the repository root) and a
//! glob confined to a literal directory (`src/*`) stage everything under it
//! and are not reported (a directory is not told apart from a file without
//! reading the filesystem); a git alias
//! whose body is `add -A` / `commit -a`; the `GIT_*` environment.
//!
//! Here-documents inside `$(…)`: the substitution is read with
//! [`closed_substitution_end_strict`], which models a here-document body as
//! data (an apostrophe in it, `don't`, is not a quote; a `)` in it closes
//! nothing), so `-m "$(cat <<'EOF'` … `EOF` … `)"` is one closed word and
//! not reported. The argument text is read from the raw segment, newlines
//! included (see `raw_args`). Over-approximation, deliberately on the refusing
//! side: a body
//! with no exact terminator line (indented, a substring of a longer line, or
//! missing), an unreadable delimiter, an UNQUOTED delimiter whose body holds
//! `$`, `` ` `` or `\` (it is expanded), a here-document inside a backtick
//! body, and argument tokens that cannot be matched back to the raw segment
//! (they are then re-joined with spaces, so every here-document looks
//! unterminated) all make the word undeterminable.

use super::git::{adj_class, Adj};
use crate::detect::redirect::words::redirect_word_shape;
use crate::detect::segment::closed_substitution_end_strict;

/// A provable whole-tree stage is reported as the `stage_sweep` word; its
/// wording lives in the `git-stage-sweep` rule (`rules/git.toml`) — ONE wording
/// so [`crate::rule_id`] files the class under one signature.
fn sweep_class() -> Option<Adj> {
    Some(Adj::new(adj_class::STAGE_SWEEP, ""))
}

/// The word and reason when the argv cannot be determined.
fn undetermined(why: &str) -> Option<Adj> {
    Some(Adj::new(
        adj_class::STAGE_UNDETERMINED,
        format!(
            "blastguard cannot determine whether this git add/commit is whole-tree staging \
({why}), which sweeps other sessions' uncommitted work into this commit — stage explicit \
paths instead; a commit message is readable as `git commit -F - <<'EOF'` … `EOF`"
        ),
    ))
}

/// One argv word after quote removal.
#[derive(Default)]
struct Word {
    /// The literal text (expansions contribute nothing).
    text: String,
    /// Some of the content is a runtime expansion: the text is not the word.
    opaque: bool,
    /// An UNQUOTED expansion or brace list: the shell may turn this one token
    /// into any number of words, so not even the word count is known.
    split: bool,
    /// An UNQUOTED glob character (`*`, `?`, `[`): the shell may expand the
    /// word into several. Harmless only when every word it can become lies
    /// under a literal directory ([`glob_bounded_by_literal_dir`]); see
    /// `classify`.
    glob: bool,
    /// An UNQUOTED `>` or `<` is part of the word: a redirect operator.
    redirect: bool,
    /// The word as written, filled when the word ends.
    raw: String,
    /// Char index of the word's first character in the source.
    start: usize,
}

/// Remove the redirections from `words` (`>`, `2>&1`, `>!`, `< f` …): an
/// operator word, and the word it owns when its target is detached. A
/// redirect-bearing word that does not start with an operator is `Err`.
fn strip_redirect_words(words: Vec<Word>) -> Result<Vec<Word>, &'static str> {
    let mut out = Vec::with_capacity(words.len());
    let mut skip_next = false;
    for w in words {
        if std::mem::take(&mut skip_next) {
            continue;
        }
        if !w.redirect {
            out.push(w);
            continue;
        }
        match redirect_word_shape(&w.text) {
            Some(owns_next) => skip_next = owns_next,
            None => return Err("a redirection that does not start its word"),
        }
    }
    Ok(out)
}

/// Skip a `$`-expansion or backquote starting at `chars[i]`, marking `w`
/// opaque. Returns the index just past it.
fn expansion(chars: &[char], i: usize, w: &mut Word) -> Result<usize, &'static str> {
    let next = chars.get(i + 1).copied();
    if chars[i] == '`' || next == Some('(') {
        let end =
            closed_substitution_end_strict(chars, i).ok_or("an unclosed command substitution")?;
        w.opaque = true;
        return Ok(end + 1);
    }
    match next {
        Some('{') => {
            let close = chars[i + 2..]
                .iter()
                .position(|&c| c == '}')
                .ok_or("an unclosed ${…}")?;
            w.opaque = true;
            Ok(i + 2 + close + 1)
        }
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            let mut j = i + 1;
            while chars
                .get(j)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                j += 1;
            }
            w.opaque = true;
            Ok(j)
        }
        Some(c) if c.is_ascii_digit() || "@*#?$!-".contains(c) => {
            w.opaque = true;
            Ok(i + 2)
        }
        _ => {
            w.text.push('$');
            Ok(i + 1)
        }
    }
}

/// Body of a `"…"` starting just past the opening quote. Returns the index
/// just past the closing quote.
fn double_quoted(chars: &[char], mut i: usize, w: &mut Word) -> Result<usize, &'static str> {
    while let Some(&c) = chars.get(i) {
        match c {
            '"' => return Ok(i + 1),
            '\\' => match chars.get(i + 1) {
                Some(&d) if matches!(d, '$' | '`' | '"' | '\\') => {
                    w.text.push(d);
                    i += 2;
                }
                // A line continuation: the shell removes the pair. A real
                // newline is only present when the text is the raw segment
                // (`raw_args`); re-joined tokens hold no newline.
                Some('\n') => i += 2,
                // The words may have been re-joined with single spaces (see
                // `raw_args`), so whether this was an escaped newline (a
                // continuation) is not known; not modelled.
                Some(d) if d.is_whitespace() => return Err("a backslash before whitespace"),
                Some(_) => {
                    w.text.push('\\');
                    i += 1;
                }
                None => return Err("an unclosed double quote"),
            },
            '$' | '`' => i = expansion(chars, i, w)?,
            c => {
                w.text.push(c);
                i += 1;
            }
        }
    }
    Err("an unclosed double quote")
}

/// One argv word of [`shell_argv`].
#[derive(Clone)]
pub(crate) struct ArgvWord {
    /// The word as written (quotes and glob characters kept).
    pub raw: String,
    /// The word after quote removal.
    pub text: String,
    /// `text` IS the word: no expansion and no brace list in it.
    pub determined: bool,
    /// An unquoted glob character: the shell may expand it into several words.
    pub glob: bool,
}

/// The argv of a command line's argument text: its words, without the
/// redirections (they belong to the command, not to its arguments), and
/// whether one of them reads stdin (`< f`, `<<`). `Err` when the text cannot
/// be split (an unclosed quote) or a redirect word does not start with its
/// operator.
pub(crate) struct Argv {
    pub words: Vec<ArgvWord>,
    pub stdin_redirect: bool,
}

pub(crate) fn shell_argv(text: &str) -> Result<Argv, &'static str> {
    let mut words = Vec::new();
    let mut stdin_redirect = false;
    let mut skip_next = false;
    for w in shell_words(text)? {
        if std::mem::take(&mut skip_next) {
            continue;
        }
        if !w.redirect {
            words.push(ArgvWord {
                raw: w.raw,
                determined: !(w.opaque || w.split),
                glob: w.glob,
                text: w.text,
            });
            continue;
        }
        match redirect_word_shape(&w.text) {
            Some(owns_next) => {
                skip_next = owns_next;
                stdin_redirect |= w
                    .text
                    .trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
                    .starts_with('<');
            }
            None => return Err("a redirection that does not start its word"),
        }
    }
    Ok(Argv {
        words,
        stdin_redirect,
    })
}

/// Split the argument text into the argv words bash would produce, with
/// quote removal, without performing any expansion.
fn shell_words(text: &str) -> Result<Vec<Word>, &'static str> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut w = Word::default();
    let mut in_word = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        // Backslash-newline outside quotes is a line continuation: bash
        // removes the pair before splitting words, so it neither ends nor
        // starts a word (`a\<newline>b` is `ab`; `a \<newline>  b` is two
        // words). A newline is only present in the raw segment text
        // (`raw_args`); re-joined tokens never hold one, so there a lone `\`
        // still reaches the "backslash before whitespace" refusal below.
        if c == '\\' && chars.get(i + 1) == Some(&'\n') {
            i += 2;
            continue;
        }
        if c.is_whitespace() {
            if in_word {
                w.raw = chars[w.start..i].iter().collect();
                out.push(std::mem::take(&mut w));
                in_word = false;
            }
            i += 1;
            continue;
        }
        let at_start = !in_word;
        in_word = true;
        if at_start {
            w.start = i;
        }
        match c {
            '\'' => {
                let end = chars[i + 1..]
                    .iter()
                    .position(|&d| d == '\'')
                    .ok_or("an unclosed single quote")?;
                w.text.extend(&chars[i + 1..i + 1 + end]);
                i += end + 2;
            }
            '"' => i = double_quoted(&chars, i + 1, &mut w)?,
            '\\' => match chars.get(i + 1) {
                Some(&d) if !d.is_whitespace() => {
                    w.text.push(d);
                    i += 2;
                }
                // A `\` that ends the text. The splitters keep every `\X`
                // pair together, so a segment can end in a lone `\` only
                // where a newline followed it (a line continuation that the
                // reading being judged split at; the line-continuation
                // reading, `shell_lex::line_continuation_reading`, judges the
                // joined argv in addition) or at the end of the command,
                // where bash drops it (measured, /bin/bash 3.2: `bash -c
                // 'printf "[%s]\n" a \'` prints `[a]`). Either way it adds
                // nothing to this argv.
                None => {
                    // A lone `\` is no word at all (not an empty pathspec).
                    if at_start {
                        in_word = false;
                    }
                    i += 1;
                }
                _ => return Err("a backslash before whitespace or at the end"),
            },
            '$' if chars.get(i + 1) == Some(&'\'') => {
                // ANSI-C quoting: the escapes are not decoded, the word is
                // opaque.
                let mut j = i + 2;
                loop {
                    match chars.get(j) {
                        Some('\\') => j += 2,
                        Some('\'') => break,
                        Some(_) => j += 1,
                        None => return Err("an unclosed $'…'"),
                    }
                }
                w.opaque = true;
                i = j + 1;
            }
            '$' if chars.get(i + 1) == Some(&'"') => i = double_quoted(&chars, i + 2, &mut w)?,
            '$' | '`' => {
                i = expansion(&chars, i, &mut w)?;
                // An unquoted expansion is word-split by the shell.
                w.split |= w.opaque;
            }
            '*' | '?' | '[' => {
                w.text.push(c);
                w.glob = true;
                i += 1;
            }
            '{' => {
                // Brace list or sequence later in the same token.
                let tail: String = chars[i + 1..]
                    .iter()
                    .take_while(|c| !c.is_whitespace())
                    .collect();
                if tail.contains(',') || tail.contains("..") {
                    w.split = true;
                }
                w.text.push(c);
                i += 1;
            }
            '~' if at_start => {
                w.text.push(c);
                w.opaque = true;
                i += 1;
            }
            c => {
                // `src>log` is the word `src` and the redirect `>log`; only a
                // digit-only prefix (`2>`) is the operator's own fd number.
                if (c == '>' || c == '<')
                    && !w.redirect
                    && !w.text.chars().all(|d| d.is_ascii_digit())
                {
                    w.raw = chars[w.start..i].iter().collect();
                    out.push(std::mem::take(&mut w));
                    w.start = i;
                }
                w.redirect |= c == '>' || c == '<';
                w.text.push(c);
                i += 1;
            }
        }
    }
    if in_word {
        w.raw = chars[w.start..].iter().collect();
        out.push(w);
    }
    Ok(out)
}

/// True for a pathspec that matches the whole tree (or the current
/// directory's whole subtree, or an ancestor's) — see the module doc.
fn whole_tree_pathspec(p: &str) -> bool {
    if p.starts_with(':') || (p.contains(['*', '?', '[']) && !glob_bounded_by_literal_dir(p)) {
        return true;
    }
    // Lexically normalised, nothing below the starting directory remains
    // (`.`, `./`, `..`, `a/..`, the empty pathspec, `/`). Any other path —
    // an absolute path naming the repository root included — is a directory
    // or file pathspec: the residual named in the module doc.
    let mut depth: usize = 0;
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => depth = depth.saturating_sub(1),
            _ => depth += 1,
        }
    }
    depth == 0
}

/// True for a glob pathspec confined to a literal directory (user ruling
/// 2026-11-18): the text before the first glob character (`*`, `?`, `[`)
/// holds a `/`, and the directory before the last such `/` is a relative
/// literal path none of whose components is empty, `.` or `..`; the
/// pathspec does not start with `:` (magic) or `-` (an option once
/// expanded), and no component anywhere is `..` (`src/*/../..` expands to
/// the tree root). Every path the shell expansion can produce, and every
/// path git's own pathspec glob can match, then lies under that directory —
/// the same as the explicit directory pathspec `git add src/`. A bare `*`,
/// `*.rs`, `./*.rs`, `../x/*` or an absolute prefix is not confined this way
/// (restrictive side).
fn glob_bounded_by_literal_dir(p: &str) -> bool {
    let Some(first) = p.find(['*', '?', '[']) else {
        return false;
    };
    let Some(slash) = p[..first].rfind('/') else {
        return false;
    };
    let dir = &p[..slash];
    !p.starts_with([':', '-', '/'])
        && !dir.is_empty()
        && dir
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
        && !p.split('/').any(|c| c == "..")
}

/// How a long option behaves, by full name.
#[derive(Clone, Copy, PartialEq)]
enum Long {
    /// Stages the whole tree (judged with the pathspec for `add`).
    Sweep,
    /// Paths come from a file: always reported.
    FromFile,
    /// Takes a required value (`--opt v` or `--opt=v`).
    Value,
    /// Takes no value, or an optional one that must be stuck (`--opt=v`).
    Flag,
}

const ADD_LONG: &[(&str, Long)] = &[
    ("all", Long::Sweep),
    ("no-ignore-removal", Long::Sweep),
    ("update", Long::Sweep),
    ("renormalize", Long::Sweep),
    ("pathspec-from-file", Long::FromFile),
    ("chmod", Long::Value),
    ("dry-run", Long::Flag),
    ("verbose", Long::Flag),
    ("interactive", Long::Flag),
    ("patch", Long::Flag),
    ("edit", Long::Flag),
    ("force", Long::Flag),
    ("intent-to-add", Long::Flag),
    ("refresh", Long::Flag),
    ("ignore-errors", Long::Flag),
    ("ignore-missing", Long::Flag),
    ("ignore-removal", Long::Flag),
    ("no-all", Long::Flag),
    ("sparse", Long::Flag),
    ("pathspec-file-nul", Long::Flag),
    ("no-warn-embedded-repo", Long::Flag),
];

const COMMIT_LONG: &[(&str, Long)] = &[
    ("all", Long::Sweep),
    ("pathspec-from-file", Long::FromFile),
    ("message", Long::Value),
    ("file", Long::Value),
    ("reuse-message", Long::Value),
    ("reedit-message", Long::Value),
    ("template", Long::Value),
    ("author", Long::Value),
    ("date", Long::Value),
    ("cleanup", Long::Value),
    ("trailer", Long::Value),
    ("fixup", Long::Value),
    ("squash", Long::Value),
    ("gpg-sign", Long::Flag),
    ("untracked-files", Long::Flag),
    ("amend", Long::Flag),
    ("no-edit", Long::Flag),
    ("edit", Long::Flag),
    ("allow-empty", Long::Flag),
    ("allow-empty-message", Long::Flag),
    ("no-post-rewrite", Long::Flag),
    ("no-verify", Long::Flag),
    ("verify", Long::Flag),
    ("signoff", Long::Flag),
    ("no-signoff", Long::Flag),
    ("no-gpg-sign", Long::Flag),
    ("reset-author", Long::Flag),
    ("include", Long::Flag),
    ("only", Long::Flag),
    ("interactive", Long::Flag),
    ("patch", Long::Flag),
    ("dry-run", Long::Flag),
    ("short", Long::Flag),
    ("branch", Long::Flag),
    ("porcelain", Long::Flag),
    ("long", Long::Flag),
    ("null", Long::Flag),
    ("verbose", Long::Flag),
    ("quiet", Long::Flag),
    ("status", Long::Flag),
    ("no-status", Long::Flag),
    ("ahead-behind", Long::Flag),
    ("no-ahead-behind", Long::Flag),
    ("pathspec-file-nul", Long::Flag),
    ("no-all", Long::Flag),
];

/// Resolve a long option name the way git's parse-options does: an exact
/// name, else every name it is a prefix of. `None` = no such option (git
/// errors, but blastguard cannot tell what was meant: undetermined). When
/// several names match, the most restrictive kind wins (`Sweep`/`FromFile`
/// over the rest; `Value` over `Flag`, so a possible value is skipped rather
/// than read as a pathspec).
fn long_kind(table: &[(&str, Long)], name: &str) -> Option<Long> {
    if let Some((_, k)) = table.iter().find(|(n, _)| *n == name) {
        return Some(*k);
    }
    let matches: Vec<Long> = table
        .iter()
        .filter(|(n, _)| !name.is_empty() && n.starts_with(name))
        .map(|(_, k)| *k)
        .collect();
    [Long::Sweep, Long::FromFile, Long::Value, Long::Flag]
        .into_iter()
        .find(|k| matches.contains(k))
}

/// Which `git` subcommand is being classified.
#[derive(Clone, Copy, PartialEq)]
enum Sub {
    Add,
    Commit,
}

/// Short options of `git add`: all boolean; `A` and `u` sweep.
fn add_short(cluster: &str) -> Result<bool, &'static str> {
    let mut sweep = false;
    for c in cluster.chars() {
        match c {
            'A' | 'u' => sweep = true,
            'n' | 'v' | 'f' | 'i' | 'p' | 'e' | 'N' => {}
            _ => return Err("an unknown git add short option"),
        }
    }
    Ok(sweep)
}

/// Short options of `git commit`. Returns (sweeps, the NEXT word is a value).
fn commit_short(cluster: &str) -> Result<(bool, bool), &'static str> {
    let mut sweep = false;
    let chars: Vec<char> = cluster.chars().collect();
    for (k, &c) in chars.iter().enumerate() {
        match c {
            'a' => sweep = true,
            // Required value: the rest of the cluster, or the next word.
            'm' | 'F' | 'C' | 'c' | 't' => return Ok((sweep, k + 1 == chars.len())),
            // Optional value, stuck only: the rest of the cluster is it.
            'u' | 'S' => return Ok((sweep, false)),
            'p' | 's' | 'n' | 'e' | 'i' | 'o' | 'v' | 'q' | 'z' | 'h' => {}
            _ => return Err("an unknown git commit short option"),
        }
    }
    Ok((sweep, false))
}

/// The text of `args` as it stands in `seg`, newlines included, when `args`
/// are exactly the trailing whitespace-separated tokens of `seg` (which they
/// are when the segment analyser split them from it). `None` when they are
/// not, or `seg` is unknown; the caller then re-joins the tokens with single
/// spaces, which loses every newline — a here-document inside `$(…)` is then
/// unreadable and [`closed_substitution_end_strict`] reports it unclosed
/// (undetermined).
fn raw_args<'s>(seg: Option<&'s str>, args: &[&str]) -> Option<&'s str> {
    let seg = seg?;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in seg.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                spans.push((s, i));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        spans.push((s, seg.len()));
    }
    let first = spans.len().checked_sub(args.len())?;
    let tail = &spans[first..];
    if tail.iter().zip(args).any(|(&(s, e), a)| &seg[s..e] != *a) {
        return None;
    }
    Some(tail.first().map_or("", |&(s, _)| &seg[s..]))
}

fn classify(sub: Sub, args: &[&str], seg: Option<&str>) -> Option<Adj> {
    let joined;
    let text = match raw_args(seg, args) {
        Some(raw) => raw,
        None => {
            joined = args.join(" ");
            joined.as_str()
        }
    };
    let words = match shell_words(text) {
        Ok(w) => w,
        Err(why) => return undetermined(why),
    };
    // Redirections are no pathspecs (`git add -A 2>&1`, backlog ffa05737 D2):
    // drop each operator (with its target word when detached). An unquoted
    // `>`/`<` inside a word that does not START with an operator
    // (`a>b`) cannot be read as one thing: undetermined.
    let words = match strip_redirect_words(words) {
        Ok(w) => w,
        Err(why) => return undetermined(why),
    };
    // An unquoted glob confined to a literal directory may become several
    // words, but each lies under that directory and none can be an option
    // (`glob_bounded_by_literal_dir`), so the word count does not matter.
    if words
        .iter()
        .any(|w| w.split || (w.glob && (w.opaque || !glob_bounded_by_literal_dir(&w.text))))
    {
        return undetermined("an unquoted expansion, glob or brace list the shell may split");
    }
    let table = if sub == Sub::Add {
        ADD_LONG
    } else {
        COMMIT_LONG
    };
    let mut sweep = false;
    let mut pathspecs: Vec<&Word> = Vec::new();
    let mut it = words.iter();
    let mut options_end = false;
    while let Some(w) = it.next() {
        if options_end || w.text == "-" || !w.text.starts_with('-') {
            if !options_end && w.opaque {
                // A runtime value could be an option as well as a path.
                return undetermined("a runtime expansion where an option may stand");
            }
            pathspecs.push(w);
            continue;
        }
        if w.opaque {
            return undetermined("a runtime expansion inside an option word");
        }
        if w.text == "--" {
            options_end = true;
            continue;
        }
        let takes_next = if let Some(long) = w.text.strip_prefix("--") {
            let (name, stuck) = match long.split_once('=') {
                Some((n, _)) => (n, true),
                None => (long, false),
            };
            match long_kind(table, name) {
                None => return undetermined("an unknown long option"),
                Some(Long::FromFile) => {
                    return undetermined("--pathspec-from-file: the paths are not on the line")
                }
                Some(Long::Sweep) => {
                    sweep = true;
                    false
                }
                Some(Long::Value) => !stuck,
                Some(Long::Flag) => false,
            }
        } else {
            let cluster = &w.text[1..];
            let res = if sub == Sub::Add {
                add_short(cluster).map(|s| (s, false))
            } else {
                commit_short(cluster)
            };
            match res {
                Ok((s, next)) => {
                    sweep |= s;
                    next
                }
                Err(why) => return undetermined(why),
            }
        };
        if takes_next && it.next().is_none() {
            return undetermined("an option is missing its value");
        }
    }
    if pathspecs.iter().any(|p| p.opaque) {
        return undetermined("a pathspec that is a runtime expansion");
    }
    if pathspecs.iter().any(|p| whole_tree_pathspec(&p.text)) {
        return sweep_class();
    }
    // `git add -A <path>` is limited to the path; `git commit -a` sweeps
    // whatever follows it.
    if sweep && (sub == Sub::Commit || pathspecs.is_empty()) {
        return sweep_class();
    }
    None
}

/// The class word for `git add` / `git stage`; `args` are the raw tokens after
/// the subcommand. `None` = nothing to report.
pub fn add_class(args: &[&str], seg: Option<&str>) -> Option<Adj> {
    classify(Sub::Add, args, seg)
}

/// The class word for `git commit`; `args` are the raw tokens after the
/// subcommand. `None` = nothing to report.
pub fn commit_class(args: &[&str], seg: Option<&str>) -> Option<Adj> {
    classify(Sub::Commit, args, seg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(sub: Sub, line: &str) -> &'static str {
        let toks: Vec<&str> = line.split_whitespace().collect();
        match classify(sub, &toks, Some(line)) {
            None => "allow",
            Some(_) => "ask",
        }
    }

    #[test]
    fn add_cases() {
        for (line, want) in [
            ("-A", "ask"),
            ("--all", "ask"),
            ("--al", "ask"),
            ("--a", "ask"),
            ("-u", "ask"),
            ("--update", "ask"),
            ("--up", "ask"),
            ("--renormalize", "ask"),
            ("--no-ignore-removal", "ask"),
            ("-vA", "ask"),
            (".", "ask"),
            ("./", "ask"),
            ("..", "ask"),
            ("-- .", "ask"),
            (":/", "ask"),
            (":!foo", "ask"),
            ("'*'", "ask"),
            ("*", "ask"),
            // User ruling 2026-11-18: a glob with a literal directory prefix
            // before its first glob character is Allow like `git add src/`;
            // bare `*` / `'*'` / `'*.rs'` above and below stay whole-tree Ask.
            ("src/*.rs", "allow"),
            ("'*.rs'", "ask"),
            ("$F", "ask"),
            ("\"$F\"", "ask"),
            ("~", "ask"),
            ("--pathspec-from-file=x", "ask"),
            ("--bogus", "ask"),
            ("-Z", "ask"),
            ("'unclosed", "ask"),
            // Controls.
            ("tracked.txt", "allow"),
            ("-- tracked.txt", "allow"),
            ("-A tracked.txt", "allow"),
            ("-u src/a.rs", "allow"),
            ("-N new.txt", "allow"),
            ("--chmod +x run.sh", "allow"),
            ("--chmod=+x run.sh", "allow"),
            ("\"a file.txt\"", "allow"),
            ("", "allow"),
        ] {
            assert_eq!(v(Sub::Add, line), want, "git add {line}");
        }
    }

    #[test]
    fn commit_cases() {
        for (line, want) in [
            ("-a -m wip", "ask"),
            ("-am wip", "ask"),
            ("-va", "ask"),
            ("-avm wip", "ask"),
            ("--all -m wip", "ask"),
            ("--al -m wip", "ask"),
            ("-a -m wip -- tracked.txt", "ask"),
            ("-m wip .", "ask"),
            ("-m wip -- .", "ask"),
            ("-m wip :/", "ask"),
            ("-m $MSG", "ask"),
            ("-m wip $F", "ask"),
            ("-m *", "ask"),
            ("--pathspec-from-file x", "ask"),
            ("-Q", "ask"),
            ("-m", "ask"),
            ("-m \"$(echo hi", "ask"),
            // Controls: `a` as a value, not the flag.
            ("-m msg", "allow"),
            ("-mabc", "allow"),
            ("-m -a", "allow"),
            ("-m 'use -a here'", "allow"),
            ("-F a.txt", "allow"),
            ("-Fa", "allow"),
            ("-C abc", "allow"),
            ("-Sabc -m x", "allow"),
            ("-uall -m x", "allow"),
            ("--message=-a", "allow"),
            ("--message -a", "allow"),
            ("--author a -m x", "allow"),
            ("-m msg -- tracked.txt", "allow"),
            // The here-document message as the Bash tool sends it (real
            // newlines) is Allow; the same text on ONE line has no terminator
            // line, so the here-document never ends: undeterminable, Ask.
            ("-m \"$(cat <<'EOF'\nfix: thing\nEOF\n)\"", "allow"),
            ("-m \"$(cat <<'EOF'\nfix: don't\nEOF\n)\"", "allow"),
            ("-m \"$(cat <<'EOF' fix: thing EOF )\"", "ask"),
            ("-m \"$(cat <<EOF\nfix: $(id)\nEOF\n)\"", "ask"),
            ("-m \"fix $X\"", "allow"),
            ("--amend --no-edit", "allow"),
            ("-m x --trailer \"Condukt-Task: r/t\"", "allow"),
        ] {
            assert_eq!(v(Sub::Commit, line), want, "git commit {line}");
        }
    }
}
