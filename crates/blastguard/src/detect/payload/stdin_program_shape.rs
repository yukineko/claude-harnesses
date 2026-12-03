//! Verdict shapes for a program that arrives on stdin (user ruling 2026-12-02,
//! backlog aa561e6d). Moved out of `payload.rs` verbatim (file-growth cap).

use super::super::program_shape::{ProgramFeed, Shape};
use super::super::{normalized_command, Decision};

/// The verdict for an `xargs` whose command is built from input blastguard
/// cannot read. When each input item IS the program
/// (`xargs -I{} sh -c '{}'`, `program_text`) the shape is a Deny; otherwise
/// it stays the Ask it always was.
pub(super) fn xargs_fed_verdict(stage: &str, inner: &str, program_text: bool) -> Decision {
    // Deny / Ask and the wording are `rules/stdin_program.toml`'s.
    super::super::stdin_program_call::xargs(stage, inner, program_text)
}

/// The `shape` text for a stage that takes its program from stdin.
///
/// A program fed on stdin that blastguard cannot read is a Deny, EXCEPT when
/// the feeder is an `echo` / `printf` — those carry literal text on the
/// command line (the ruling leaves `echo 'ls' | sh` to the literal reading),
/// so when that text could not be read the verdict stays the Ask it always
/// was. The exception travels as the typed [`ProgramFeed`], never as text in
/// the reason (user input is spliced into that text). `prev_stage` is the
/// stage before this one, if any.
pub(super) fn stdin_program_shape(stage: &str, prev_stage: Option<&str>) -> Shape {
    let echo_fed = prev_stage.is_some_and(|prev| {
        super::super::split_segments(prev)
            .last()
            .and_then(|seg| super::super::quote_aware_words(seg).into_iter().next())
            .is_some_and(|w| matches!(normalized_command(&w).as_str(), "echo" | "printf"))
    });
    let torn_by_quote =
        |s: &str| s.matches('\'').count() % 2 == 1 || s.matches('"').count() % 2 == 1;
    // A stage whose quotes do not balance (a `|` inside a quoted word split the
    // line in the wrong place) is not a pipe feeding a program: keep the Ask.
    let echo_fed = echo_fed || torn_by_quote(stage) || prev_stage.is_some_and(torn_by_quote);
    let feed = if echo_fed {
        ProgramFeed::StdinLiteralFeeder
    } else {
        ProgramFeed::Stdin
    };
    Shape::new(
        format!("`{}` takes its program from stdin", stage.trim()),
        feed,
    )
}
