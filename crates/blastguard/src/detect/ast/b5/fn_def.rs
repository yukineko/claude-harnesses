//! A line that defines a shell function must not skip the B.5 layer
//! (backlog fix-fndef-b5, REDs `tests/red_fn_def_b5_*_20261204.rs` and
//! `red_fn_def_in_word_20261204.rs`; user ruling 2026-11-20 "the AST gains
//! function definitions"), split out of `b5.rs` (file-growth cap).
//!
//! [`analyze`] answers `Undetermined(Unsupported)` for a function definition,
//! and ruling 2026-11-18 (b) gives a parse failure no B.5 opinion, so
//! `f() { :; }; bash src/a.sh` was Allow while the same line without the
//! definition is Ask. Exception to 2026-11-18 (b), in three steps:
//!
//! 1. `Unsupported` -> retry with [`analyze_with_function_definitions`], which
//!    evaluates the body once (variables, cwd and stdin late-bound) and emits
//!    its commands, so B.5 judges the body commands (called or not) and the
//!    commands around the definition.
//! 2. The retry is `Unsupported` again: if the line defines a function
//!    ANYWHERE (`walk::program_defines_function`: a `Command::Function` in
//!    the parsed program, walked through every command position and every
//!    word, including `$( )` / backquotes, parameter-expansion operands,
//!    arithmetic, `[[ ]]` operands, assignment values and nested programs) it
//!    cannot be analysed, which is undetermined: Ask regardless of its other
//!    words (main-session ruling 2026-12-04, CLAUDE.md section 3). No
//!    evaluator reason string and no interpreter-word match decides it.
//! 3. Otherwise (`coproc ls`, `(( i++ ))`, `let i=j+1`, `echo ${x:-$(ls)}`:
//!    unsupported but no definition) the legacy opinion applies.
//!
//! A line the retry can list (`f() { echo hi; }; f`, `f() { :; }`) is judged
//! normally.

use super::*;
use crate::detect::ast::{analyze_with_function_definitions, Script};

mod walk;

/// `text`'s script for the B.5 layer, or the layer's decision when there is none.
pub(super) fn script(text: &str) -> Result<Script, Decision> {
    match analyze(text) {
        Analysis::Known(s) => Ok(s),
        Analysis::Undetermined(Cause::Unsupported(why)) => {
            match analyze_with_function_definitions(text) {
                Analysis::Known(s) => Ok(s),
                Analysis::Undetermined(Cause::Unsupported(w2))
                    if walk::program_defines_function(text) =>
                {
                    Err(undetermined(format!(
                        "the line defines a function the evaluator cannot list ({w2}; first: {why})"
                    )))
                }
                // Unsupported again with no definition: legacy opinion.
                Analysis::Undetermined(Cause::Unsupported(_)) => Err(
                    closed_heredoc::parse_failure_opinion(text, &Cause::Unsupported(why)),
                ),
                // Any other second-analysis cause (in practice a Panic of the
                // second evaluation) was never walked, so whether the line
                // defines a function is unknown: cannot determine ->
                // restrictive side.
                Analysis::Undetermined(c2) => Err(undetermined(format!(
                    "the second analysis of a line with an unsupported construct could not complete ({c2:?}; first: {why})"
                ))),
            }
        }
        Analysis::Undetermined(c) => Err(closed_heredoc::parse_failure_opinion(text, &c)),
    }
}
