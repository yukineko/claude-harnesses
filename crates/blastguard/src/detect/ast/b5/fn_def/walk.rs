//! Does a line define a shell function ANYWHERE (backlog fix-fndef-b5, RED
//! `tests/red_fn_def_in_word_20261204.rs`)? Split out of `b5/fn_def.rs`.
//!
//! Walks the parsed program (`parse::parse`) over every node that can hold a
//! command, and, through the word parser (`parse::parse_word`), every word:
//! command substitutions (`$( )`, backquotes), the operands of parameter
//! expansions (`${x:-$( )}`, patterns, replacements, subscripts, substring
//! offsets), arithmetic expressions, `[[ ]]` operands, assignment values
//! (array elements too), redirect targets and here-document bodies (parsed
//! with the here-document grammar; a quoted-delimiter body is inert and
//! skipped), `for` /
//! `case` words, and process substitutions. A nested program is parsed and
//! walked in turn. The match arms are exhaustive on purpose: a new parser
//! node is a compile error here, not a silent hole. A text or word that does
//! not parse counts as defining one (cannot determine -> the restrictive
//! side). This is the ONLY decision input: no evaluator reason string is read.

use crate::detect::ast::parse::{parse, parse_word};
use crate::detect::ast::support::parse_heredoc_contained;
use brush_parser::ast as bp;
use brush_parser::word as bw;

/// `text` (a whole program) holds a `Command::Function` somewhere.
pub(super) fn program_defines_function(text: &str) -> bool {
    match parse(text) {
        Ok(p) => p.complete_commands.iter().any(list),
        Err(_) => true,
    }
}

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

fn redirects(r: &Option<bp::RedirectList>) -> bool {
    r.as_ref().is_some_and(|r| r.0.iter().any(redirect))
}

fn command(c: &bp::Command) -> bool {
    match c {
        bp::Command::Function(_) => true,
        bp::Command::Simple(s) => {
            s.word_or_name.as_ref().is_some_and(|w| word(&w.value))
                || s.prefix
                    .iter()
                    .flat_map(|p| p.0.iter())
                    .chain(s.suffix.iter().flat_map(|p| p.0.iter()))
                    .any(item)
        }
        bp::Command::Compound(cc, r) => compound(cc) || redirects(r),
        bp::Command::ExtendedTest(t, r) => test_expr(&t.expr) || redirects(r),
    }
}

fn item(i: &bp::CommandPrefixOrSuffixItem) -> bool {
    match i {
        bp::CommandPrefixOrSuffixItem::IoRedirect(r) => redirect(r),
        bp::CommandPrefixOrSuffixItem::Word(w) => word(&w.value),
        bp::CommandPrefixOrSuffixItem::AssignmentWord(a, w) => {
            assignment_name(&a.name)
                || word(&w.value)
                || match &a.value {
                    bp::AssignmentValue::Scalar(v) => word(&v.value),
                    bp::AssignmentValue::Array(es) => es
                        .iter()
                        .any(|(k, v)| k.as_ref().is_some_and(|k| word(&k.value)) || word(&v.value)),
                }
        }
        bp::CommandPrefixOrSuffixItem::ProcessSubstitution(_, sub) => list(&sub.list),
    }
}

fn assignment_name(n: &bp::AssignmentName) -> bool {
    match n {
        bp::AssignmentName::VariableName(_) => false,
        bp::AssignmentName::ArrayElementName(_, index) => word(index),
    }
}

fn redirect(r: &bp::IoRedirect) -> bool {
    match r {
        bp::IoRedirect::File(_, _, t) => match t {
            bp::IoFileRedirectTarget::Filename(w) | bp::IoFileRedirectTarget::Duplicate(w) => {
                word(&w.value)
            }
            bp::IoFileRedirectTarget::Fd(_) => false,
            bp::IoFileRedirectTarget::ProcessSubstitution(_, sub) => list(&sub.list),
        },
        // A quoted-delimiter body is inert data (no expansion, no command
        // text). An expanding body is parsed with the here-document grammar
        // (as the evaluator does), not the word grammar: `it's` is text
        // there. A body that does not parse stays the restrictive side.
        bp::IoRedirect::HereDocument(_, h) => {
            h.requires_expansion
                && match parse_heredoc_contained(&h.doc.value) {
                    Ok(pieces) => pieces.iter().any(|p| piece(&p.piece)),
                    Err(_) => true,
                }
        }
        bp::IoRedirect::HereString(_, w) => word(&w.value),
        bp::IoRedirect::OutputAndError(w, _) => word(&w.value),
    }
}

fn test_expr(e: &bp::ExtendedTestExpr) -> bool {
    match e {
        bp::ExtendedTestExpr::And(a, b) | bp::ExtendedTestExpr::Or(a, b) => {
            test_expr(a) || test_expr(b)
        }
        bp::ExtendedTestExpr::Not(a) | bp::ExtendedTestExpr::Parenthesized(a) => test_expr(a),
        bp::ExtendedTestExpr::UnaryTest(_, w) => word(&w.value),
        bp::ExtendedTestExpr::BinaryTest(_, a, b) => word(&a.value) || word(&b.value),
    }
}

fn arith(a: &Option<bp::UnexpandedArithmeticExpr>) -> bool {
    a.as_ref().is_some_and(|a| word(&a.value))
}

fn compound(c: &bp::CompoundCommand) -> bool {
    use bp::CompoundCommand as C;
    match c {
        C::Arithmetic(a) => word(&a.expr.value),
        C::ArithmeticForClause(f) => {
            arith(&f.initializer) || arith(&f.condition) || arith(&f.updater) || list(&f.body.list)
        }
        C::BraceGroup(b) => list(&b.list),
        C::Subshell(s) => list(&s.list),
        C::ForClause(f) => f.values.iter().flatten().any(|w| word(&w.value)) || list(&f.body.list),
        C::WhileClause(w) | C::UntilClause(w) => list(&w.0) || list(&w.1.list),
        C::IfClause(i) => {
            list(&i.condition)
                || list(&i.then)
                || i.elses
                    .iter()
                    .flatten()
                    .any(|e| e.condition.iter().any(list) || list(&e.body))
        }
        C::CaseClause(c) => {
            word(&c.value.value)
                || c.cases
                    .iter()
                    .any(|i| i.patterns.iter().any(|p| word(&p.value)) || i.cmd.iter().any(list))
        }
        C::Coprocess(p) => p.name.as_ref().is_some_and(|n| word(&n.value)) || command(&p.body),
    }
}

/// `s` is one shell word; any command text inside it defines a function.
fn word(s: &str) -> bool {
    match parse_word(s) {
        Ok(pieces) => pieces.iter().any(|p| piece(&p.piece)),
        Err(_) => true,
    }
}

fn piece(p: &bw::WordPiece) -> bool {
    use bw::WordPiece as W;
    match p {
        W::Text(_)
        | W::SingleQuotedText(_)
        | W::AnsiCQuotedText(_)
        | W::EscapeSequence(_)
        | W::TildeExpansion(_) => false,
        W::DoubleQuotedSequence(v) | W::GettextDoubleQuotedSequence(v) => {
            v.iter().any(|x| piece(&x.piece))
        }
        W::ParameterExpansion(pe) => parameter_expr(pe),
        W::CommandSubstitution(s) | W::BackquotedCommandSubstitution(s) => {
            program_defines_function(s)
        }
        W::ArithmeticExpression(a) => word(&a.value),
    }
}

fn parameter(p: &bw::Parameter) -> bool {
    match p {
        bw::Parameter::Positional(_)
        | bw::Parameter::Special(_)
        | bw::Parameter::Named(_)
        | bw::Parameter::NamedWithAllIndices { .. } => false,
        bw::Parameter::NamedWithIndex { index, .. } => word(index),
    }
}

fn opt(s: &Option<String>) -> bool {
    s.as_ref().is_some_and(|s| word(s))
}

fn parameter_expr(e: &bw::ParameterExpr) -> bool {
    use bw::ParameterExpr as P;
    match e {
        P::Parameter { parameter: p, .. } | P::ParameterLength { parameter: p, .. } => parameter(p),
        P::Transform { parameter: p, .. } => parameter(p),
        P::UseDefaultValues {
            parameter: p,
            default_value: v,
            ..
        }
        | P::AssignDefaultValues {
            parameter: p,
            default_value: v,
            ..
        } => parameter(p) || opt(v),
        P::IndicateErrorIfNullOrUnset {
            parameter: p,
            error_message: v,
            ..
        } => parameter(p) || opt(v),
        P::UseAlternativeValue {
            parameter: p,
            alternative_value: v,
            ..
        } => parameter(p) || opt(v),
        P::RemoveSmallestSuffixPattern {
            parameter: p,
            pattern: v,
            ..
        }
        | P::RemoveLargestSuffixPattern {
            parameter: p,
            pattern: v,
            ..
        }
        | P::RemoveSmallestPrefixPattern {
            parameter: p,
            pattern: v,
            ..
        }
        | P::RemoveLargestPrefixPattern {
            parameter: p,
            pattern: v,
            ..
        }
        | P::UppercaseFirstChar {
            parameter: p,
            pattern: v,
            ..
        }
        | P::UppercasePattern {
            parameter: p,
            pattern: v,
            ..
        }
        | P::LowercaseFirstChar {
            parameter: p,
            pattern: v,
            ..
        }
        | P::LowercasePattern {
            parameter: p,
            pattern: v,
            ..
        } => parameter(p) || opt(v),
        P::Substring {
            parameter: p,
            offset,
            length,
            ..
        } => parameter(p) || word(&offset.value) || arith(length),
        P::ReplaceSubstring {
            parameter: p,
            pattern,
            replacement,
            ..
        } => parameter(p) || word(pattern) || opt(replacement),
        P::VariableNames { .. } | P::MemberKeys { .. } => false,
    }
}
