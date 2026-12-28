//! B1: deny a Bash command whose `fde` subcommand cannot be told apart from a
//! hidden verb, and a read-only flag that is not a standalone call (split out
//! of `gate.rs`, which is at its line cap).

use harness_core::verdict::Verdict;

use super::{fde_subcommand, readonly, FdeSub};

/// The verdict for `command`, or `None` when neither rule applies.
///
/// The exact read-only forms ([`readonly::is_allowed_fde_readonly`]) pass. Else:
///
/// - the subcommand cannot be statically resolved to a literal: a `$` / `$(...)`
///   / backtick / glob word before or as the subcommand, no subcommand word, or
///   a command that does not lex (unterminated quote) yet names an `fde` word.
///   Denied for every verb: a hidden verb could be `push-grant` or
///   `ask-record`.
/// - [`FdeSub::ReadonlyFlag`] (`fde --version` / `-V` / `--help` / `-h`) in any
///   other shape (chained, redirected, env-prefixed, wrapped, other path).
///
/// A here-document body is data when its consumer does not interpret it, so a
/// body line like `fde $x` is not an invocation (R2 of fde-gate-fp). The
/// bodies that [`crate::heredoc::strip_inert_bodies`] removes (every quoted
/// body, and an unquoted body with no `$(` / backtick) are dropped from this
/// check only if the remaining command is fully resolved and names no
/// shell-like consumer (see [`crate::textwords::bodies_are_data`]:
/// `bash <<'EOF'` runs its body). Otherwise the whole text is judged, bodies
/// included.
pub(super) fn verdict(command: &str) -> Option<Verdict> {
    // 1d95c3fd: an inline interpreter program whose reach cannot be read off its text.
    if let Some(v) = crate::interp_gate::verdict(command) {
        return Some(v);
    }
    if readonly::is_allowed_fde_readonly(command) {
        return None;
    }
    let inert = crate::heredoc::strip_inert_bodies(command);
    let command = if inert != command && crate::textwords::bodies_are_data(&inert) {
        inert.as_str()
    } else {
        command
    };
    let (unresolved, flag) = match crate::bashwords::simple_commands(command) {
        Some(cmds) => {
            let subs: Vec<_> = cmds.iter().filter_map(|w| fde_subcommand(w)).collect();
            (
                subs.contains(&FdeSub::Unresolved),
                subs.contains(&FdeSub::ReadonlyFlag),
            )
        }
        None => {
            let is_delim = |c: char| c.is_whitespace() || "<>|;&()'\"`".contains(c);
            let names_fde = command.split(is_delim).any(|w| {
                let b = w.rsplit('/').next().unwrap_or("");
                b == "fde" || b.starts_with("fde-")
            });
            (names_fde, false)
        }
    };
    if unresolved {
        return Some(Verdict::violation(
            "the Bash command runs `fde` but its subcommand word cannot be statically \
             resolved to a literal (`$`, `$(...)`, backtick, glob, unterminated quote); \
             write the subcommand literally",
        ));
    }
    flag.then(|| {
        Verdict::violation(
            "`fde --version`, `-V`, `--help` and `-h` are allowed only as a standalone call \
             (nothing chained or redirected, no environment variable prefix, no path to \
             the program)",
        )
    })
}
