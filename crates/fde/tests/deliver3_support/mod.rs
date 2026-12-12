// Shared helpers for the fde-deliver3 tests. Integration-test helper: unwrap/expect/panic are intended.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md section 2(a)).
//!
//! A test file declares `mod common; mod deliver_support; mod deliver2_support;
//! mod deliver3_support;`. The ledger is written directly (`fde evidence` is
//! never called, A1); this module only adds the span reading of commands that
//! hold LF or TAB, and a pair checker that includes the absence of words.

use crate::deliver2_support::*;
use crate::deliver_support::*;

/// A command as it reads inside a code span of test-spec.md: each LF is one
/// space and a TAB is its visible form (fde-deliver R5 (2), text.rs `visible()`).
pub fn span_form(s: &str) -> String {
    s.replace('\n', " ").replace('\t', "<U+0009>")
}

/// Whole cell of traceability.csv and whole code span of test-spec.md (span form).
pub fn assert_pair(d: &Docs, cmd: &str, want: &str) {
    assert_cell(d, cmd, want);
    assert_spans(d, &span_form(cmd), &span_form(want));
}

/// Run the (command, expected cell) pairs through `fde deliver`, check cells and
/// spans, then check that none of `absent` appears in any of the three documents.
pub fn check(pairs: &[(&str, &str)], absent: &[&str]) -> Docs {
    let cmds: Vec<&str> = pairs.iter().map(|(c, _)| *c).collect();
    let d = fixture("s", &["a"], &cmds).deliver_docs();
    for (cmd, want) in pairs {
        assert_pair(&d, cmd, want);
    }
    for w in absent {
        assert_absent(&d, w);
    }
    d
}

/// `check` plus: no `sekretvalue` word in any of the three documents.
pub fn check_secrets(pairs: &[(&str, &str)]) -> Docs {
    check(pairs, &["sekretvalue"])
}
