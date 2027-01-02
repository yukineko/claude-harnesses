#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 635742b4: `fde decide --chosen '... git --ext-diff ...'` is denied
//! because the word `git` inside one quoted prose argument reads as an unknown
//! program wrapping git. `fde decide` records the text; it never runs it.
//! Does not prove: the same for other programs, or inside a repo cwd.

mod support;
use support::*;

const NOW: i64 = T0 + 5;

#[test]
#[ignore = "backlog RED: prose 'git' inside a quoted fde decide argument is denied"]
fn quoted_prose_mentioning_git_is_not_denied() {
    let sb = Sandbox::new();
    let out = tempfile::TempDir::new().unwrap();
    let cmd = "fde decide --question 'which diff' --chosen 'use git --ext-diff for review'";
    let o = sb.gate_bash("B", out.path(), cmd, NOW);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_deny(&o), "must allow {cmd:?}: {}", o.stdout);
}
