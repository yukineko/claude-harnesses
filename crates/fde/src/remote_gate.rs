//! PreToolUse gate rule for `fde remote-apply`: the local effect of a signed
//! remote answer (ratification, push grant, forget, handover). Only `backlog
//! ask apply-signed` may run it, as a subprocess the gate never sees; run from
//! a Bash tool call it would write those records without a human answer.
//! Same shapes as `ask-record` / `push-grant`: the word check, and the text
//! check unless the command only prints text (a grep mention stays allowed).

use harness_core::verdict::Verdict;

use std::path::Path;

use crate::gate::{guard_area, invokes_fde_verb, only_prints_text, word_invokes_fde_verb, Checked};

const VERB: &str = "remote-apply";

/// `Some(violation)` when the Bash `command` invokes `fde remote-apply`.
fn remote_apply_verdict(command: &str) -> Option<Verdict> {
    if word_invokes_fde_verb(command, VERB)
        || (invokes_fde_verb(command, VERB) && !only_prints_text(command))
    {
        return Some(Verdict::violation(
            "the Bash command names `fde remote-apply`, the local effect of a signed remote \
             answer; only `backlog ask apply-signed` may run it (run from Bash it would write \
             ratification / push-grant / forget / handover records without a human answer)",
        ));
    }
    None
}

const HUMAN_ONLY: &str = "the remote trust store (`~/.harness/remote/trusted-keys`, \
    `revoked-keys`) is human-only: the model may not enroll or revoke keys or write those \
    files. The human registers keys by typing `! backlog remote enroll ...` in the prompt \
    or by running it in their own terminal";

/// `backlog [opts] remote enroll|revoke` anywhere in `command` (text check on
/// delimiter-split tokens: wrappers, env prefixes, absolute paths, `sh -c`,
/// `&&` all reduce to the same tokens). Over-broad on purpose (denies).
fn invokes_trust_change(command: &str) -> bool {
    let toks: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || "<>|;&()'\"`".contains(c))
        .filter(|t| !t.is_empty())
        .collect();
    let Some(first) = toks
        .iter()
        .position(|t| t.rsplit('/').next() == Some("backlog") || t.contains('$'))
    else {
        return false;
    };
    toks[first + 1..]
        .windows(2)
        .any(|w| w[0] == "remote" && (w[1] == "enroll" || w[1] == "revoke"))
}

/// The Bash-command rules of this module: `fde remote-apply`, and
/// `backlog remote enroll|revoke` (not when the command only prints text).
pub(crate) fn bash_verdict(command: &str) -> Option<Verdict> {
    if invokes_trust_change(command) && !only_prints_text(command) {
        return Some(Verdict::violation(HUMAN_ONLY));
    }
    remote_apply_verdict(command)
}

/// The human-only areas of `gate::state_dir_guard`: `<fde_home>/push-human.toml`
/// (generic state-dir verdict) and the trust store `<account home>/.harness/remote`
/// AS A WHOLE, through the same `guard_area` machinery as `~/.fde` (removal,
/// rename, symlink replacement, cp/rsync into it, cd-relative writes, globs,
/// the `~/.harness` ancestor, Write/Edit on anything under it). `home` is the
/// account home the gate already resolved, so an unset `$HOME` denies nothing
/// unrelated; the area is the same one `harness_core::remote_sig` reads.
pub(crate) fn human_only_files(checked: &Checked, fde_home: &Path, home: &Path) -> Option<Verdict> {
    if let Some(v) = guard_area(checked, &fde_home.join("push-human.toml")) {
        return Some(v);
    }
    let area = home.join(".harness");
    if let Checked::Bash { command, .. } = checked {
        if glob_reaches(command, &area, home) {
            return Some(Verdict::violation(HUMAN_ONLY));
        }
    }
    guard_area(checked, &area).map(|_| Verdict::violation(HUMAN_ONLY))
}

/// A glob word whose literal prefix (after `~` / `$HOME` expansion to the
/// account home) is inside `area` or a prefix of it: it may name something in
/// the area even when it matches nothing today, so it is denied. Relative
/// globs are judged by the cwd / `cd` checks of `guard_area`.
fn glob_reaches(command: &str, area: &Path, home: &Path) -> bool {
    let Some(area) = area.to_str() else {
        return true;
    };
    let Some(home) = home.to_str() else {
        return true;
    };
    command
        .split(|c: char| c.is_whitespace() || "<>|;&()'\"`=".contains(c))
        .filter(|t| t.contains(['*', '?', '[']))
        .any(|t| {
            let expanded = ["${HOME}", "$HOME", "~"]
                .iter()
                .find_map(|p| t.strip_prefix(p).map(|r| format!("{home}{r}")))
                .unwrap_or_else(|| t.to_string());
            if !expanded.starts_with('/') {
                return false;
            }
            let end = expanded.find(['*', '?', '[']).unwrap_or(expanded.len());
            let prefix = &expanded[..end];
            area.starts_with(prefix) || prefix.starts_with(area)
        })
}
