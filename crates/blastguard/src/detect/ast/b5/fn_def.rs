//! A line that defines a shell function must not skip the B.5 layer
//! (backlog fix-fndef-b5, RED `tests/red_fn_def_b5_bypass_20261204.rs`; user
//! ruling 2026-11-20 "the AST gains function definitions"), split out of
//! `b5.rs` (file-growth cap).
//!
//! [`analyze`] answers `Undetermined(Unsupported)` for a function definition,
//! and ruling 2026-11-18 (b) gives a parse failure no B.5 opinion, so
//! `f() { :; }; bash src/a.sh` was Allow while the same line without the
//! definition is Ask. Exception to 2026-11-18 (b): for `Unsupported` the layer
//! retries with [`analyze_with_function_definitions`], which evaluates the
//! body once (variables, cwd and stdin late-bound) and emits its commands, so
//! B.5 judges the body commands (called or not) and the commands around the
//! definition. When even that retry is `Unsupported` the line cannot be
//! analysed, which is undetermined, and the layer resolves it to Ask
//! UNCONDITIONALLY (main-session ruling 2026-12-04, CLAUDE.md section 3): no
//! textual interpreter-word match decides it (`f() { :; } >x; ./src/a.sh`
//! has no interpreter word and was Allow). A line the retry can list
//! (`f() { echo hi; }; f`, `f() { :; }`) is judged normally.

use super::*;
use crate::detect::ast::{analyze_with_function_definitions, Script};

/// `text`'s script for the B.5 layer, or the layer's decision when there is none.
pub(super) fn script(text: &str) -> Result<Script, Decision> {
    match analyze(text) {
        Analysis::Known(s) => Ok(s),
        Analysis::Undetermined(Cause::Unsupported(why)) => {
            match analyze_with_function_definitions(text) {
                Analysis::Known(s) => Ok(s),
                Analysis::Undetermined(Cause::Unsupported(w2)) => Err(undetermined(format!(
                    "the line defines a function the evaluator cannot list ({w2}; first: {why})"
                ))),
                _ => Err(closed_heredoc::parse_failure_opinion(
                    text,
                    &Cause::Unsupported(why),
                )),
            }
        }
        Analysis::Undetermined(c) => Err(closed_heredoc::parse_failure_opinion(text, &c)),
    }
}
