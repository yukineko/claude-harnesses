//! fde-t23 R1: the one-file exception to the state-dir guard — the model may
//! write exactly `<account home>/.fde/push.toml` (split out of `gate.rs`, which
//! is at its line cap).
//!
//! User ruling 2026-12-14: `push.toml` (the delegated-push `remotes` list) is no
//! longer a gate target. Everything else under `<home>/.fde` stays protected:
//! `push-grants/`, the human-only override `push-human.toml` (fde-t23 R2), and
//! the state dir. The exception is narrow on purpose (spec A2):
//!
//! * the path must be the literal `<home>/.fde/push.toml` (or its canonical
//!   spelling) — no `.`/`..` component — AND canonicalize to itself, so a
//!   `push.toml` that is a symlink (into the state dir, `push-grants/`,
//!   `push-human.toml`, ...) is NOT excepted and is judged by where it points;
//! * `<home>/.fde` itself being a symlink disables the exception entirely;
//! * a `push.toml` whose link count is not 1 (a hardlink of a protected file) is
//!   denied, in every state-dir configuration;
//! * for Bash the exception is per word: only the resolvable words that are
//!   exactly that path (and the exact occurrences of it in the command text) are
//!   set aside; any other word touching a protected area still denies the whole
//!   command, so `ln -s <protected> push.toml`, `mv|cp <protected> push.toml`,
//!   `cp a push.toml <state>/x` and `push.toml.bak` are all still denied. The
//!   cwd is never excepted (cwd in `<home>/.fde` denies);
//! * (backlog 0368414e) only a content read/write of the exact file is excepted:
//!   a Bash word that goes below it (`push.toml/x`, `push.toml/../x`,
//!   `push.toml/./x`, `push.toml/`) is denied outright in either spelling, and a
//!   command that has `ln`/`mkdir`/`mv`/`cp`/`rm`... (see `ENTRY_COMMANDS`) next
//!   to the exact word is denied — otherwise `ln -sfn . push.toml` followed by
//!   a write below it would write the state dir in two allowed commands.

use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};

use super::{canonical_lenient, BashWord, Checked};

/// The exact file: `lit` as spelled under the account home, `canon` with the
/// `.fde` directory canonicalized.
pub(super) struct Exact {
    lit: PathBuf,
    canon: PathBuf,
}

/// What [`apply`] decided.
pub(super) enum Applied {
    /// Nothing to set aside; the ordinary guards run on the request unchanged.
    Unchanged,
    /// The request writes exactly `push.toml`; the exact words/text were removed
    /// from the request and the guards run on what is left.
    Scrubbed,
    /// An Edit-tool write of exactly `push.toml`: nothing else is touched.
    Exempt,
    /// Decided here (a hardlinked / unreadable `push.toml`).
    Verdict(Verdict),
}

/// The exact file for account home `home`; `None` (no exception) when `.fde` is
/// a symlink or cannot be canonicalized.
pub(super) fn exact(home: &Path) -> Option<Exact> {
    let fde = home.join(".fde");
    match std::fs::symlink_metadata(&fde) {
        Ok(m) if !m.file_type().is_symlink() => {}
        _ => return None,
    }
    let Determination::Known(c) = canonical_lenient(&fde) else {
        return None;
    };
    Some(Exact {
        lit: fde.join("push.toml"),
        canon: c.join("push.toml"),
    })
}

/// `p` is absolute, free of `.` / `..`, and spelled as `lit` or `canon`.
fn is_literal(ex: &Exact, p: &Path) -> bool {
    p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
        && (p == ex.lit || p == ex.canon)
}

/// Deny when `push.toml` exists with a link count other than 1 (a hardlink of a
/// protected file would let a write reach it); absent is fine.
fn link_check(ex: &Exact) -> Option<Verdict> {
    match std::fs::symlink_metadata(&ex.canon) {
        Ok(m) if m.file_type().is_symlink() => Some(Verdict::violation(format!(
            "{} is a symlink: writing through it could reach the state dir",
            ex.canon.display()
        ))),
        Ok(m) if m.nlink() == 1 => None,
        Ok(m) => Some(Verdict::violation(format!(
            "{} has link count {} (not 1): it may be a hardlink of a protected file under \
             <home>/.fde, so writing it is denied",
            ex.canon.display(),
            m.nlink()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(Verdict::undetermined(format!(
            "cannot stat {}: {e}; push.toml cannot be shown not to be a hardlink",
            ex.canon.display()
        ))),
    }
}

/// Remove the exact occurrences of `pat` (delimited on both sides) from `text`.
fn scrub_one(text: &str, pat: &str) -> String {
    const LEFT: &[char] = &[';', '&', '|', '<', '>', '(', '\'', '"'];
    const RIGHT: &[char] = &[';', '&', '|', '<', '>', ')', '\'', '"'];
    let mut out = String::with_capacity(text.len());
    let mut rest = 0;
    while let Some(i) = text[rest..].find(pat).map(|i| i + rest) {
        let end = i + pat.len();
        let l_ok = text[..i]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || LEFT.contains(&c));
        let r_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || RIGHT.contains(&c));
        out.push_str(&text[rest..i]);
        if !(l_ok && r_ok) {
            out.push_str(pat);
        }
        rest = end;
    }
    out.push_str(&text[rest..]);
    out
}

/// Commands that create/replace/remove the `push.toml` directory entry (link,
/// directory, rename, copy-as-destination, delete) rather than read or write
/// its content. They are never excepted (backlog 0368414e).
const ENTRY_COMMANDS: &[&str] = &[
    "ln", "link", "mkdir", "mv", "cp", "rm", "rmdir", "unlink", "install", "rsync", "ditto",
    "truncate", "touch", "chmod", "chown", "chgrp", "tar", "unzip",
];

/// The word spelled as an absolute path (`~/` expanded to `home`), without
/// normalizing `.` / `..` — `None` for a relative or non-path spelling.
fn spelled_absolute(spelled: &str, home: &Path) -> Option<String> {
    if let Some(rest) = spelled.strip_prefix("~/") {
        return Some(format!("{}/{}", home.to_str()?, rest));
    }
    spelled.starts_with('/').then(|| spelled.to_string())
}

/// `s` goes strictly below `pat` (`pat/...`, including `pat/` and `pat/..`).
fn strictly_below(s: &str, pat: &str) -> bool {
    s.strip_prefix(pat)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// A word that uses `push.toml` as a directory (`push.toml/x`, `push.toml/../x`,
/// `push.toml/./x`, `push.toml/`), by its spelling or by where it resolves. Such a
/// word is never the exact file: if `push.toml` is a symlink or a directory it
/// reaches the state dir through it (backlog 0368414e).
fn under_push_toml(ex: &Exact, w: &BashWord) -> bool {
    let BashWord::Path {
        spelled,
        canonical,
        raw,
        ..
    } = w
    else {
        return false;
    };
    let strictly = |p: &Path| p.starts_with(&ex.canon) && p != ex.canon;
    if strictly(raw) || matches!(canonical, Determination::Known(p) if strictly(p)) {
        return true;
    }
    let Some(home) = ex.lit.parent().and_then(Path::parent) else {
        return true;
    };
    let Some(s) = spelled_absolute(spelled, home) else {
        return false;
    };
    [ex.lit.to_str(), ex.canon.to_str()]
        .into_iter()
        .flatten()
        .any(|pat| strictly_below(&s, pat))
}

/// Program names whose string arguments run as shell code (`-c` payloads, `eval`).
const SHELL_RUNNERS: &[&str] = &[
    "bash", "sh", "zsh", "dash", "ksh", "ash", "mksh", "fish", "eval",
];
const MAX_PAYLOAD_DEPTH: usize = 3;

/// Whether any word of `cmds` is an [`ENTRY_COMMANDS`] program, looking inside the string
/// arguments of a command that runs a shell (`bash -c '...'`, `eval '...'`; backlog c13488fb:
/// the absolute spelling inside a wrapper was one opaque word and so was never inspected).
/// `None` when a payload does not lex or the nesting is too deep (undeterminable).
fn has_entry_command(cmds: &[Vec<Option<String>>], depth: usize) -> Option<bool> {
    let mut found = false;
    for cmd in cmds {
        let base = |w: &String| w.rsplit('/').next().unwrap_or(w).to_string();
        if cmd
            .iter()
            .flatten()
            .any(|w| ENTRY_COMMANDS.contains(&base(w).as_str()))
        {
            found = true;
        }
        if !cmd
            .iter()
            .flatten()
            .any(|w| SHELL_RUNNERS.contains(&base(w).as_str()))
        {
            continue;
        }
        if depth >= MAX_PAYLOAD_DEPTH {
            return None;
        }
        for w in cmd.iter().flatten().filter(|w| !w.starts_with('-')) {
            let inner = crate::bashwords::simple_commands(w)?;
            if has_entry_command(&inner, depth + 1)? {
                found = true;
            }
        }
    }
    Some(found)
}

/// Deny verdict for a Bash command that treats `push.toml` as anything but a
/// plain content read/write of the exact file; `None` when it does not.
/// Entry commands are also searched inside `bash -c` / `sh -c` / `eval` strings; an
/// unparsable inner string is denied (undetermined).
fn bash_misuse(ex: &Exact, words: &[BashWord], text: &str) -> Option<Verdict> {
    if let Some(w) = words.iter().find(|w| under_push_toml(ex, w)) {
        let spelled = match w {
            BashWord::Path { spelled, .. } => spelled.as_str(),
            _ => "",
        };
        return Some(Verdict::violation(format!(
            "the word `{spelled}` uses {} as a directory: only the exact file push.toml is \
             writable, never a path below it",
            ex.lit.display()
        )));
    }
    let is_exact = |w: &BashWord| exact_word(ex, w);
    if !words.iter().any(is_exact) {
        return None;
    }
    let Some(cmds) = crate::bashwords::simple_commands(text) else {
        return Some(Verdict::undetermined(
            "the command does not lex, so a link/mkdir/rename/copy/remove of push.toml cannot be \
             ruled out",
        ));
    };
    let entry_op =
        match has_entry_command(&cmds, 0) {
            Some(b) => b,
            None => return Some(Verdict::undetermined(
                "a `bash -c` / `sh -c` / `eval` payload next to push.toml does not lex or nests \
                 too deeply, so a link/mkdir/rename/copy/remove of push.toml cannot be ruled out",
            )),
        };
    entry_op.then(|| {
        Verdict::violation(format!(
            "{} may only be read or written as a file; link, mkdir, mv, cp, rm and the like on it \
             are not excepted",
            ex.lit.display()
        ))
    })
}

fn exact_word(ex: &Exact, w: &BashWord) -> bool {
    match w {
        BashWord::Path {
            spelled,
            canonical: Determination::Known(p),
            via_glob: false,
            ..
        } => (is_literal(ex, Path::new(spelled)) || home_spelling(spelled)) && *p == ex.canon,
        _ => false,
    }
}

/// (backlog dbff045b) `~/.fde/push.toml`, `~<name>/.fde/push.toml`, `$HOME/...`,
/// `${HOME}/...`: a home-relative spelling of the exact file. It is only accepted
/// together with `canonical == ex.canon` (the word really resolves to the account
/// home's file) and a `push.toml` that is not a symlink ([`link_check`]); entry
/// commands (`ln`/`rm`/`mv`/`cp`...) and words below `push.toml/` stay denied by
/// [`bash_misuse`], which is what keeps `ln -sfn . ~/.fde/push.toml` out.
fn home_spelling(spelled: &str) -> bool {
    let Some(head) = spelled.strip_suffix("/.fde/push.toml") else {
        return false;
    };
    head == "$HOME"
        || head == "${HOME}"
        || head.strip_prefix('~').is_some_and(|n| {
            n.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// Set the exact `push.toml` aside in `checked` (see the module doc).
/// `spelled_relative`: an Edit-tool path the payload gave relative to the cwd (never excepted).
pub(super) fn apply(checked: &mut Checked, ex: &Exact, spelled_relative: bool) -> Applied {
    match checked {
        Checked::Path { path, raw_path, .. } => {
            if !spelled_relative && is_literal(ex, raw_path) && *path == ex.canon {
                match link_check(ex) {
                    Some(v) => Applied::Verdict(v),
                    None => Applied::Exempt,
                }
            } else {
                Applied::Unchanged
            }
        }
        Checked::Bash { words, text, .. } => {
            if let Some(v) = bash_misuse(ex, words, text) {
                return Applied::Verdict(v);
            }
            let is_exact = |w: &BashWord| exact_word(ex, w);
            if !words.iter().any(is_exact) {
                return Applied::Unchanged;
            }
            if let Some(v) = link_check(ex) {
                return Applied::Verdict(v);
            }
            let spelled: Vec<String> = words
                .iter()
                .filter(|w| is_exact(w))
                .filter_map(|w| match w {
                    BashWord::Path { spelled, .. } => Some(spelled.clone()),
                    _ => None,
                })
                .collect();
            words.retain(|w| !is_exact(w));
            let mut t = text.clone();
            let pats = [ex.lit.to_str(), ex.canon.to_str()]
                .into_iter()
                .flatten()
                .chain(spelled.iter().map(String::as_str));
            for pat in pats {
                t = scrub_one(&t, pat);
            }
            *text = t;
            Applied::Scrubbed
        }
    }
}
