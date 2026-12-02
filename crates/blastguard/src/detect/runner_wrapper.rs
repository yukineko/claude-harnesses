//! Package / tool runners (`uv run python`, `poetry run sh`, `npx node`, ...) as
//! command wrappers, for the question "which program reads this stage's stdin".
//!
//! `wrapped_command_heads` resolves exec-wrappers (`env`, `nice`, ...). A runner
//! is another wrapper: `cat x.sh | uv run python` feeds `x.sh` to the python that
//! `uv run` starts, but `uv` is not an interpreter, so the stdin program went
//! unjudged (review of 887c26fe, ruling 2026-12-02 「stdin 経由だけ Deny」).
//!
//! Ambiguity widens, never narrows (as in `wrapped_command_heads`): an option of
//! a runner whose arity is not modelled makes the next word a candidate AND the
//! scan continues past it, so a value-taking option missing from any table adds a
//! candidate instead of hiding the command.
//!
//! Does NOT prove: that every wrapper in the world is recognised. A command that
//! is not listed here and that starts an interpreter is still not seen through.

use super::words::{normalized_command, wrapped_command_heads};

/// Runners and the sub-command words that make them run a child command.
/// `("uv", &["run"])`: `uv run CMD`; `("uv", &["tool", "run"])`: `uv tool run CMD`.
/// An empty list means the head itself runs the command (`npx CMD`).
const RUNNERS: &[(&str, &[&[&str]])] = &[
    ("uv", &[&["run"], &["tool", "run"]]),
    ("uvx", &[&[]]),
    ("poetry", &[&["run"]]),
    ("pipenv", &[&["run"]]),
    ("pdm", &[&["run"]]),
    ("rye", &[&["run"]]),
    ("hatch", &[&["run"]]),
    ("conda", &[&["run"]]),
    ("mamba", &[&["run"]]),
    ("micromamba", &[&["run"]]),
    ("pipx", &[&["run"]]),
    ("npx", &[&[]]),
    ("bunx", &[&[]]),
    ("pnpm", &[&["exec"]]),
    ("bundle", &[&["exec"]]),
    ("pyenv", &[&["exec"]]),
    ("rbenv", &[&["exec"]]),
];

/// Where the child command's words start when `tokens[head]` is a runner
/// invoked with a sub-command that runs one; `None` for anything else.
fn runner_command_start(tokens: &[&str], head: usize) -> Option<usize> {
    let name = normalized_command(tokens[head]);
    let (_, forms) = RUNNERS.iter().find(|(n, _)| *n == name)?;
    for form in *forms {
        let mut at = head + 1;
        let mut matched = true;
        for word in *form {
            // Global options (`uv --quiet run`) may precede the sub-command.
            while tokens
                .get(at)
                .is_some_and(|t| t.starts_with('-') && t.len() > 1)
            {
                at += 1;
            }
            if tokens.get(at) == Some(word) {
                at += 1;
            } else {
                matched = false;
                break;
            }
        }
        if matched {
            return Some(at);
        }
    }
    None
}

/// Indices that may be the child command among `tokens[from..]`: every word that
/// is not an option, plus the value slot of an option whose arity is unknown.
/// Stops at the first word that cannot be an option value.
fn child_candidates(tokens: &[&str], from: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut value_pending = false;
    let mut j = from;
    while let Some(&t) = tokens.get(j) {
        if t == "--" {
            if j + 1 < tokens.len() {
                out.push(j + 1);
            }
            break;
        }
        if t.starts_with('-') && t.len() > 1 {
            value_pending = !t.contains('=');
            j += 1;
            continue;
        }
        out.push(j);
        j += 1;
        if value_pending {
            value_pending = false;
            continue;
        }
        break;
    }
    out
}

/// [`wrapped_command_heads`], also seeing through the runners in [`RUNNERS`]
/// (and exec-wrappers behind them, and runners behind those).
pub(super) fn command_heads(tokens: &[&str]) -> Vec<usize> {
    expand(tokens, 0)
}

fn expand(tokens: &[&str], start: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for h in wrapped_command_heads(&tokens[start..]) {
        let h = h + start;
        out.push(h);
        if let Some(from) = runner_command_start(tokens, h) {
            for c in child_candidates(tokens, from) {
                out.extend(expand(tokens, c));
            }
        }
    }
    out
}
