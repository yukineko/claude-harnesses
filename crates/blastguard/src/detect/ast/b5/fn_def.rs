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
//! definition. When even that retry is `Unsupported` AND the line really
//! defines a function (`defines_function`: a `Command::Function` in the AST,
//! or an evaluator reason naming one) it cannot be analysed, which is
//! undetermined, and the layer resolves it to Ask regardless of its other
//! words (main-session ruling 2026-12-04, CLAUDE.md section 3): no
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
                Analysis::Undetermined(Cause::Unsupported(w2))
                    if defines_function(text, &why, &w2) =>
                {
                    Err(undetermined(format!(
                        "the line defines a function the evaluator cannot list ({w2}; first: {why})"
                    )))
                }
                _ => Err(closed_heredoc::parse_failure_opinion(
                    text,
                    &Cause::Unsupported(why),
                )),
            }
        }
        Analysis::Undetermined(c) => Err(closed_heredoc::parse_failure_opinion(text, &c)),
    }
}

/// Whether the line really defines a function: a `Command::Function` anywhere
/// in the parsed program (nested compound bodies and process substitutions
/// included), or either evaluator reason names a function definition (that
/// covers a definition inside a `$( )` word, which the walk does not enter).
/// A parse failure here counts as a definition (cannot determine -> Ask side).
/// Other `Unsupported` lines (`coproc`, arithmetic, `${x:-$(ls)}`) have no
/// function and keep the legacy opinion.
fn defines_function(text: &str, why: &str, w2: &str) -> bool {
    use brush_parser::ast as bp;
    fn list(l: &bp::CompoundList) -> bool {
        l.0.iter().any(|item| {
            let ao = &item.0;
            std::iter::once(&ao.first)
                .chain(ao.additional.iter().map(|a| match a {
                    bp::AndOr::And(p) | bp::AndOr::Or(p) => p,
                }))
                .any(|p| p.seq.iter().any(command))
        })
    }
    fn command(c: &bp::Command) -> bool {
        match c {
            bp::Command::Function(_) => true,
            bp::Command::Simple(s) => s
                .prefix
                .iter()
                .flat_map(|p| p.0.iter())
                .chain(s.suffix.iter().flat_map(|p| p.0.iter()))
                .any(|i| match i {
                    bp::CommandPrefixOrSuffixItem::ProcessSubstitution(_, sub) => list(&sub.list),
                    _ => false,
                }),
            bp::Command::Compound(cc, _) => compound(cc),
            bp::Command::ExtendedTest(..) => false,
        }
    }
    fn compound(c: &bp::CompoundCommand) -> bool {
        use bp::CompoundCommand as C;
        match c {
            C::Arithmetic(_) => false,
            C::BraceGroup(b) => list(&b.list),
            C::Subshell(s) => list(&s.list),
            C::ForClause(f) => list(&f.body.list),
            C::ArithmeticForClause(f) => list(&f.body.list),
            C::WhileClause(w) | C::UntilClause(w) => list(&w.0) || list(&w.1.list),
            C::IfClause(i) => {
                list(&i.condition)
                    || list(&i.then)
                    || i.elses
                        .iter()
                        .flatten()
                        .any(|e| e.condition.iter().any(list) || list(&e.body))
            }
            C::CaseClause(c) => c.cases.iter().any(|i| i.cmd.iter().any(list)),
            C::Coprocess(p) => command(&p.body),
        }
    }
    if why.contains("function definition") || w2.contains("function definition") {
        return true;
    }
    match crate::detect::ast::parse::parse(text) {
        Ok(program) => program.complete_commands.iter().any(list),
        Err(_) => true,
    }
}
