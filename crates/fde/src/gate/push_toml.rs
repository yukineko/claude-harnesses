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
//!   spelling; for a Bash word also exactly `~/.fde/push.toml`, whose expansion must
//!   still canonicalize to that file — `~user/` and quoted `"~/..."` are not accepted) — no `.`/`..` component — AND canonicalize to itself, so a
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
//!   cwd is never excepted (cwd in `<home>/.fde` denies).

use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};

use super::{canonical_lenient, BashWord, Checked};

/// The one tilde spelling of the file (backlog cd9c1ffe). Only a Bash word spelled exactly
/// this is accepted, and only when the word's expansion (the Bash word resolver expands an
/// unquoted leading `~/` against `$HOME`) canonicalizes to `Exact::canon`, i.e. to the account
/// home's file; `~user/`, a quoted `"~/..."` (the shell does not expand it, so it names a
/// cwd-relative path) and a `$HOME` that differs from the account home all fail that check.
const TILDE_SPELLING: &str = "~/.fde/push.toml";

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
            let is_exact = |w: &BashWord| match w {
                BashWord::Path {
                    spelled,
                    canonical: Determination::Known(p),
                    via_glob: false,
                    ..
                } => {
                    (is_literal(ex, Path::new(spelled)) || spelled == TILDE_SPELLING)
                        && *p == ex.canon
                }
                _ => false,
            };
            if !words.iter().any(is_exact) {
                return Applied::Unchanged;
            }
            if let Some(v) = link_check(ex) {
                return Applied::Verdict(v);
            }
            words.retain(|w| !is_exact(w));
            let mut t = text.clone();
            for pat in [ex.lit.to_str(), ex.canon.to_str(), Some(TILDE_SPELLING)]
                .into_iter()
                .flatten()
            {
                t = scrub_one(&t, pat);
            }
            *text = t;
            Applied::Scrubbed
        }
    }
}
