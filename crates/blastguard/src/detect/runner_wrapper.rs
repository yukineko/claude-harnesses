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

/// Every position where the child command's words may start when `tokens[head]`
/// is a runner invoked with a sub-command that runs one; empty for anything
/// else. Ambiguity widens: an option before the sub-command may or may not take
/// a value (`uv --directory /tmp run python`, `pnpm -C x exec node`), so both
/// readings are followed and every start either yields is returned. A value
/// slot that is itself the sub-command word only adds a candidate.
fn runner_command_starts(tokens: &[&str], head: usize) -> Vec<usize> {
    let name = normalized_command(tokens[head]);
    let Some((_, forms)) = RUNNERS.iter().find(|(n, _)| *n == name) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for form in *forms {
        form_starts(tokens, head + 1, form, &mut out);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Worklist over `(token position, form index)`. The reachable state set is at
/// most `(tokens + 2) * (form.len() + 1)`, so cost is polynomial in the number
/// of options before the sub-command (the naive recursion followed both option
/// readings without memoisation and was exponential). Both readings are still
/// followed, so every start either reading yields is returned.
fn form_starts(tokens: &[&str], at: usize, form: &[&str], out: &mut Vec<usize>) {
    let width = form.len() + 1;
    let mut seen = vec![false; (tokens.len() + 3) * width];
    let mut work = vec![(at, 0usize)];
    while let Some((at, fi)) = work.pop() {
        if at >= tokens.len() + 3 || std::mem::replace(&mut seen[at * width + fi], true) {
            continue;
        }
        let Some(word) = form.get(fi) else {
            out.push(at);
            continue;
        };
        let Some(&t) = tokens.get(at) else { continue };
        if t.starts_with('-') && t.len() > 1 {
            work.push((at + 1, fi));
            if !t.contains('=') {
                work.push((at + 2, fi));
            }
        } else if t == *word {
            work.push((at + 1, fi + 1));
        }
    }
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
        for from in runner_command_starts(tokens, h) {
            for c in child_candidates(tokens, from) {
                out.extend(expand(tokens, c));
            }
        }
    }
    out
}
