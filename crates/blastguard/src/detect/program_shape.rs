//! The "shape" of how a program reaches an interpreter: the human-readable lead of
//! a reason, plus a TYPED fact about where the program text came from.
//!
//! The fact used to be a marker substring inside the reason text and was read back
//! with `contains`, so any user-controlled word that spelled the marker (an
//! argument, a file name) changed the verdict. Nothing is parsed out of the text
//! any more: the verdict reads [`ProgramFeed`].

use std::fmt;

/// Where the program an interpreter runs comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProgramFeed {
    /// A program NAMED on the command line (a here-string operand, an inline
    /// operand): the text, when it is on the line, was read.
    NotStdin,
    /// stdin carries the program and its text is not on the command line. When it
    /// cannot be read this is a Deny (user ruling 2026-12-02, backlog aa561e6d).
    Stdin,
    /// stdin carries the program, fed by an `echo` / `printf` stage or by stages
    /// whose quotes do not balance: the literal text is on the command line, so
    /// unreadable text keeps the Ask it always had.
    StdinLiteralFeeder,
}

/// A reason lead (`Display`) and the typed [`ProgramFeed`] behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shape {
    text: String,
    feed: ProgramFeed,
}

impl Shape {
    pub(super) fn new(text: impl Into<String>, feed: ProgramFeed) -> Self {
        Self {
            text: text.into(),
            feed,
        }
    }

    /// A shape whose program is not delivered on stdin.
    pub(super) fn not_stdin(text: impl Into<String>) -> Self {
        Self::new(text, ProgramFeed::NotStdin)
    }

    pub(super) fn feed(&self) -> ProgramFeed {
        self.feed
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}
