//! fde-t22 R4: the gate's rule for `fde evidence import|export` (split out of
//! `gate.rs`, which is at its line cap).

use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};

use super::{canonical_lenient, is_installed_fde_bin, is_safe_word_char};
use crate::ratify;

/// fde-t22 R4: the exact standalone `fde evidence import --file F [TARGET]` /
/// `fde evidence export --out F [TARGET]` (safe-word characters only, the
/// command word `fde` or the installed binary). Returns the verb and the path
/// word; `None` for any other shape (chained, redirected, quoted, substituted,
/// env-prefixed, wrapped, extra arguments).
fn exact_evidence_transfer(command: &str) -> Option<(&'static str, String)> {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return None;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    let [cmd, "evidence", verb, flag, path, rest @ ..] = words.as_slice() else {
        return None;
    };
    if *cmd != "fde" && !is_installed_fde_bin(cmd) {
        return None;
    }
    let verb = match (*verb, *flag) {
        ("import", "--file") => "import",
        ("export", "--out") => "export",
        _ => return None,
    };
    let ok = !path.is_empty()
        && !path.starts_with('-')
        && match rest {
            [] => true,
            [t] => !t.starts_with('-'),
            _ => false,
        };
    ok.then(|| (verb, (*path).to_owned()))
}

/// Whether `command` names `fde evidence import|export` in any simple command
/// (statically resolved words; a command that does not lex is not seen here).
fn names_evidence_transfer(command: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return false;
    };
    cmds.iter().any(|words| {
        words.iter().enumerate().any(|(i, w)| {
            let Some(w) = w else { return false };
            (w == "fde" || w.rsplit('/').next() == Some("fde"))
                && matches!(words.get(i + 1), Some(Some(e)) if e == "evidence")
                && matches!(words.get(i + 2), Some(Some(v)) if v == "import" || v == "export")
        })
    })
}

/// fde-t22 R4: `fde evidence import` writes the state dir and `fde evidence
/// export --out F` writes F. Only the exact standalone form is the model's to
/// run (anything chained could hide a write); an export whose F is inside a
/// registered target or the state dir is denied. `None` = not this rule's
/// business, or the exact form with a safe path (the general rules still apply).
pub(super) fn evidence_transfer_verdict(
    command: &str,
    cwd: &Path,
    state: &Path,
) -> Option<Verdict> {
    if !names_evidence_transfer(command) {
        return None;
    }
    let Some((verb, path)) = exact_evidence_transfer(command) else {
        return Some(Verdict::violation(
            "the Bash command names `fde evidence import|export` in a form other than exactly \
             one `fde evidence import --file FILE [TARGET]` / `fde evidence export --out FILE \
             [TARGET]` (safe-word characters only, nothing chained, quoted, redirected, \
             substituted, env-prefixed or wrapped): import writes the fde state directory and \
             export writes FILE, so the whole command is denied",
        ));
    };
    if verb != "export" {
        return None;
    }
    let deny = |why: String| {
        Some(Verdict::violation(format!(
            "`fde evidence export --out {path}`: {why}; the export must be written outside \
             every registered target and the fde state directory"
        )))
    };
    let abs = if Path::new(&path).is_absolute() {
        PathBuf::from(&path)
    } else {
        cwd.join(&path)
    };
    // The file does not exist yet: judge its parent directory (symlinks resolved).
    let Some(parent) = abs.parent() else {
        return deny("it has no parent directory".into());
    };
    let canon = match canonical_lenient(parent) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => {
            return deny(format!("its location is undetermined ({why})"))
        }
    };
    let state_canon = match canonical_lenient(state) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => {
            return deny(format!("the state directory cannot be resolved ({why})"))
        }
    };
    if canon.starts_with(&state_canon) {
        return deny("it is inside the fde state directory".into());
    }
    let targets = match ratify::registered_targets(state) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => {
            return deny(format!("the registered targets cannot be read ({why})"))
        }
    };
    for t in &targets {
        match canonical_lenient(&t.root) {
            Determination::Known(r) if canon.starts_with(&r) => {
                return deny(format!("it is inside the target {}", t.root.display()))
            }
            Determination::Known(_) => {}
            Determination::Undetermined(why) => {
                return deny(format!(
                    "target {} cannot be resolved ({why})",
                    t.root.display()
                ))
            }
        }
    }
    None
}
